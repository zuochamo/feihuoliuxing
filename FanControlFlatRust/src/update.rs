use crate::model::APP_VERSION;
use crate::win;
use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const UPDATE_SOURCE: &str = r"Z:\C软件整理\feihuoliuxing";
/// 默认共享盘对应的 UNC 路径：内网用户未映射 Z: 盘时可直接通过共享访问更新源。
const UPDATE_SOURCE_UNC: &str = r"\\192.168.31.127\dieyundocm\C软件整理\feihuoliuxing";
const MANIFEST_NAME: &str = "update.json";

/// 配置中的更新源为空时回退到默认路径。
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

fn remote_candidates(remote: &str, parts: &[&str]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let base = remote.trim().trim_end_matches(['\\', '/']);
    if base.is_empty() {
        return out;
    }
    let join_from = |skip: usize| -> PathBuf {
        let mut p = PathBuf::from(base);
        for part in parts.iter().skip(skip) {
            p.push(part);
        }
        p
    };
    out.push(join_from(0));
    // 某些用户的盘符映射直接指向共享下的“C软件整理”，此时不能再拼一遍该目录。
    if let Some(first) = parts.first() {
        if !first.is_empty() && base.to_lowercase().ends_with(&first.to_lowercase()) {
            let alt = join_from(1);
            if alt != out[0] {
                out.push(alt);
            }
        }
    }
    out
}

fn mapped_remote_path(letter: &str) -> Option<String> {
    let subkey = format!("Network\\{}", letter);
    win::reg_read_string(win::HKEY_CURRENT_USER, &subkey, "RemotePath")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn resolve_drive_source(raw: &str) -> Option<PathBuf> {
    let bytes = raw.as_bytes();
    if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return None;
    }
    let rest = raw[2..].trim_start_matches(['\\', '/']);
    let parts: Vec<&str> = rest.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
    let letter = &raw[..1];
    // 先尝试同盘符映射，再枚举其他盘符映射，兼容共享被映射到其他盘符的内网用户。
    let mut letters: Vec<String> = vec![letter.to_string()];
    for sub in win::reg_enum_subkeys(win::HKEY_CURRENT_USER, "Network") {
        if sub.len() == 1 && !sub.eq_ignore_ascii_case(letter) {
            letters.push(sub);
        }
    }
    for l in letters {
        let Some(remote) = mapped_remote_path(&l) else {
            continue;
        };
        for cand in remote_candidates(&remote, &parts) {
            if cand.is_dir() {
                return Some(cand);
            }
        }
    }
    None
}

fn resolve_source(source: &str) -> PathBuf {
    let raw = source.trim();
    let direct = PathBuf::from(raw);
    if direct.is_dir() {
        return direct;
    }
    // 提权后的进程有时看不到当前用户会话映射的网络盘符，尝试用 HKCU\Network 中的 UNC 路径回退。
    if let Some(path) = resolve_drive_source(raw) {
        return path;
    }
    // 没有任何盘符映射时（例如内网其他用户），直接尝试默认共享盘的 UNC 路径。
    if raw.eq_ignore_ascii_case(UPDATE_SOURCE) && Path::new(UPDATE_SOURCE_UNC).is_dir() {
        return PathBuf::from(UPDATE_SOURCE_UNC);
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
        return Err(format!(
            "更新源不可用：{}（请确认网络共享可访问，或在「设置 → 软件更新」中修改更新源路径）",
            dir.display()
        ));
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
    use super::{effective_source, is_newer, remote_candidates, UPDATE_SOURCE};

    #[test]
    fn compares_versions() {
        assert_eq!(is_newer("0.2.0", "0.1.0"), Some(true));
        assert_eq!(is_newer("0.2.0", "0.2.0"), Some(false));
        assert_eq!(is_newer("v1.10.0", "1.9.9"), Some(true));
        assert_eq!(is_newer("0.2", "0.2.0"), Some(false));
        assert_eq!(is_newer("bad", "0.1.0"), None);
    }

    #[test]
    fn falls_back_to_default_source() {
        assert_eq!(effective_source(""), UPDATE_SOURCE);
        assert_eq!(effective_source("   "), UPDATE_SOURCE);
        assert_eq!(effective_source(r"\\nas\share\feihuoliuxing"), r"\\nas\share\feihuoliuxing");
    }

    #[test]
    fn builds_remote_candidates() {
        let parts = ["C软件整理", "feihuoliuxing"];
        let full = remote_candidates(r"\\nas\share", &parts);
        assert_eq!(full.len(), 1);
        assert_eq!(full[0].to_string_lossy(), r"\\nas\share\C软件整理\feihuoliuxing");

        let nested = remote_candidates(r"\\nas\share\C软件整理", &parts);
        assert_eq!(nested.len(), 2);
        assert_eq!(nested[1].to_string_lossy(), r"\\nas\share\C软件整理\feihuoliuxing");
    }
}
