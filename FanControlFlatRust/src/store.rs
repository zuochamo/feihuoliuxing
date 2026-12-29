use crate::uninstall::InstalledApp;
use crate::win;
use serde::Deserialize;
use std::collections::HashMap;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const STORE_JSON: &str = include_str!("../resources/store.json");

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
    #[serde(default)]
    pub winget: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub color: String,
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
    /// 以小写 winget ID 为键的可用更新信息。
    pub upgrades: HashMap<String, UpgradeInfo>,
    /// winget 执行失败时的错误描述。
    pub error: Option<String>,
}

pub fn catalog() -> Vec<StoreApp> {
    serde_json::from_str(STORE_JSON).unwrap_or_default()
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

fn match_keyword(installed_lower: &str, kw_lower: &str) -> bool {
    if kw_lower.is_empty() {
        return false;
    }
    if installed_lower == kw_lower {
        return true;
    }
    for sep in [" ", "(", "（", "-", "_"] {
        if let Some(rest) = installed_lower.strip_prefix(kw_lower) {
            if rest.starts_with(sep) {
                return true;
            }
        }
    }
    if kw_lower.chars().count() >= 6 && installed_lower.contains(kw_lower) {
        return true;
    }
    false
}

pub fn find_installed<'a>(app: &StoreApp, installed: &'a [InstalledApp]) -> Option<&'a InstalledApp> {
    let mut kws: Vec<String> = app.keywords.iter().map(|k| k.to_lowercase()).collect();
    if kws.is_empty() {
        kws.push(app.name.to_lowercase());
    }
    for a in installed {
        let n = a.name.to_lowercase();
        if kws.iter().any(|k| match_keyword(&n, k)) {
            return Some(a);
        }
    }
    None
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

fn run_install(app: &StoreApp, tx: &Sender<StoreEvent>) -> Result<String, String> {
    if let Some(winget) = resolve_winget() {
        if !app.winget.trim().is_empty() {
            return install_with_winget(&winget, app, tx);
        }
    }
    if !app.download_url.trim().is_empty() {
        let dest = download_package(app, tx)?;
        let _ = tx.send(StoreEvent::Stage {
            id: app.id.clone(),
            text: if app.silent_args.trim().is_empty() && !is_msi(&dest) {
                format!("正在启动 {} 安装程序…", app.name)
            } else {
                format!("正在安装 {}…", app.name)
            },
            progress: None,
        });
        let result = run_installer(app, &dest);
        let _ = std::fs::remove_file(&dest);
        return result;
    }
    if !app.homepage.trim().is_empty() {
        if win::shell_execute("open", &app.homepage, "", "", win::SW_SHOWNORMAL) {
            return Ok(format!("已打开 {} 官网下载页，请在浏览器中下载安装", app.name));
        }
        return Err(format!("无法打开 {} 官网", app.homepage));
    }
    Err(format!("{} 暂无可用的安装方式", app.name))
}

fn resolve_winget() -> Option<PathBuf> {
    let mut c = Command::new("winget");
    c.arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    if c.status().map(|s| s.success()).unwrap_or(false) {
        return Some(PathBuf::from("winget"));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let p = Path::new(&local)
            .join("Microsoft")
            .join("WindowsApps")
            .join("winget.exe");
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn install_with_winget(winget: &Path, app: &StoreApp, tx: &Sender<StoreEvent>) -> Result<String, String> {
    let _ = tx.send(StoreEvent::Stage {
        id: app.id.clone(),
        text: format!("正在通过 winget 安装 {}…", app.name),
        progress: None,
    });
    let (code, output) = run_winget(
        winget,
        &[
            "install",
            "--id",
            app.winget.trim(),
            "-e",
            "--silent",
            "--accept-package-agreements",
            "--accept-source-agreements",
            "--disable-interactivity",
        ],
        Duration::from_secs(1800),
    )?;
    if code == 0 || code == 3010 || code == 1641 {
        return Ok(format!("{} 已通过 winget 安装完成", app.name));
    }
    let detail = last_non_empty_line(&output);
    if detail.is_empty() {
        Err(format!("winget 安装 {} 失败（退出码 {}）", app.name, code))
    } else {
        Err(format!("winget 安装 {} 失败（退出码 {}）：{}", app.name, code, detail))
    }
}

fn last_non_empty_line(text: &str) -> String {
    text.lines()
        .rev()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string()
}

fn run_winget(winget: &Path, args: &[&str], timeout: Duration) -> Result<(i32, String), String> {
    let mut child = Command::new(winget)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("无法启动 winget：{}", e))?;
    // 异步读取 stdout/stderr，避免管道写满导致 winget 阻塞；同时轮询退出状态以支持超时。
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stdout_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(format!("等待 winget 进程失败：{}", e));
            }
        }
    };
    let stdout = stdout_reader.join().unwrap_or_default();
    let stderr = stderr_reader.join().unwrap_or_default();
    let Some(status) = status else {
        return Err("winget 执行超时".to_string());
    };
    let mut combined = String::from_utf8_lossy(&stdout).to_string();
    let err_text = String::from_utf8_lossy(&stderr);
    if !err_text.trim().is_empty() {
        if !combined.is_empty() && !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push_str(&err_text);
    }
    Ok((status.code().unwrap_or(-1), combined))
}

pub fn check_upgrades(ids: Vec<String>) -> UpgradeCheck {
    let mut wanted: Vec<String> = ids
        .iter()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    wanted.sort();
    wanted.dedup();
    let Some(winget) = resolve_winget() else {
        return UpgradeCheck {
            winget_available: false,
            upgrades: HashMap::new(),
            error: None,
        };
    };
    if wanted.is_empty() {
        return UpgradeCheck {
            winget_available: true,
            upgrades: HashMap::new(),
            error: None,
        };
    }
    match run_winget(
        &winget,
        &["upgrade", "--accept-source-agreements", "--disable-interactivity"],
        Duration::from_secs(120),
    ) {
        Ok((_, output)) => UpgradeCheck {
            winget_available: true,
            upgrades: parse_upgrade_output(&output, &wanted),
            error: None,
        },
        Err(e) => UpgradeCheck {
            winget_available: true,
            upgrades: HashMap::new(),
            error: Some(e),
        },
    }
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for ch in chars.by_ref() {
                    if ('@'..='~').contains(&ch) {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

fn match_winget_id(token: &str, wanted: &[String]) -> Option<String> {
    let low = token.to_lowercase();
    if let Some(w) = wanted.iter().find(|w| **w == low) {
        return Some(w.clone());
    }
    // winget 输出列宽不足时 ID 可能以省略号截断，允许用去尾后的前缀匹配。
    let stripped = low.strip_suffix('…').or_else(|| low.strip_suffix("..."));
    if let Some(prefix) = stripped {
        if prefix.chars().count() >= 8 {
            if let Some(w) = wanted.iter().find(|w| w.starts_with(prefix)) {
                return Some(w.clone());
            }
        }
    }
    None
}

fn starts_with_digit(s: &str) -> bool {
    s.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false)
}

fn parse_upgrade_output(output: &str, wanted: &[String]) -> HashMap<String, UpgradeInfo> {
    let mut map = HashMap::new();
    for raw in output.lines() {
        let line = strip_ansi(raw);
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 3 {
            continue;
        }
        for (i, tok) in tokens.iter().enumerate() {
            let Some(id) = match_winget_id(tok, wanted) else {
                continue;
            };
            let Some(current) = tokens.get(i + 1) else {
                continue;
            };
            let Some(available) = tokens.get(i + 2) else {
                continue;
            };
            if !starts_with_digit(current) || !starts_with_digit(available) {
                continue;
            }
            map.entry(id).or_insert_with(|| UpgradeInfo {
                current: current.to_string(),
                available: available.to_string(),
            });
            break;
        }
    }
    map
}

pub fn upgrade(app: StoreApp, tx: Sender<StoreEvent>) {
    std::thread::spawn(move || {
        let _ = tx.send(StoreEvent::Stage {
            id: app.id.clone(),
            text: format!("正在通过 winget 更新 {}…", app.name),
            progress: None,
        });
        let (ok, message) = match run_upgrade(&app) {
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

fn run_upgrade(app: &StoreApp) -> Result<String, String> {
    let Some(winget) = resolve_winget() else {
        return Err(format!("未检测到 winget，无法自动更新 {}", app.name));
    };
    if app.winget.trim().is_empty() {
        return Err(format!("{} 未配置 winget 标识，无法自动更新", app.name));
    }
    let (code, output) = run_winget(
        &winget,
        &[
            "upgrade",
            "--id",
            app.winget.trim(),
            "-e",
            "--silent",
            "--accept-package-agreements",
            "--accept-source-agreements",
            "--disable-interactivity",
        ],
        Duration::from_secs(900),
    )
    .map_err(|e| format!("更新 {} 失败：{}", app.name, e))?;
    if code == 0 || code == 3010 || code == 1641 {
        return Ok(format!(
            "{} 已通过 winget 更新完成{}",
            app.name,
            if code == 3010 || code == 1641 { "，重启后生效" } else { "" }
        ));
    }
    let detail = last_non_empty_line(&output);
    if detail.is_empty() {
        Err(format!("winget 更新 {} 失败（退出码 {}）", app.name, code))
    } else {
        Err(format!("winget 更新 {} 失败（退出码 {}）：{}", app.name, code, detail))
    }
}

fn is_msi(path: &Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().eq_ignore_ascii_case("msi"))
        .unwrap_or(false)
}

fn curl_path() -> Option<PathBuf> {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    let p = Path::new(&root).join("System32").join("curl.exe");
    if p.is_file() {
        return Some(p);
    }
    let mut c = Command::new("curl");
    c.arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    if c.status().map(|s| s.success()).unwrap_or(false) {
        return Some(PathBuf::from("curl"));
    }
    None
}

fn sanitize_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').to_string();
    if cleaned.is_empty() {
        "setup.exe".to_string()
    } else {
        cleaned
    }
}

fn package_file_name(app: &StoreApp) -> String {
    if !app.file_name.trim().is_empty() {
        return sanitize_file_name(app.file_name.trim());
    }
    let base = app.download_url.split('?').next().unwrap_or("").to_string();
    let seg = base
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or("")
        .to_string();
    let low = seg.to_lowercase();
    if low.ends_with(".exe") || low.ends_with(".msi") {
        return sanitize_file_name(&seg);
    }
    let ext = if app.download_url.to_lowercase().contains(".msi") {
        "msi"
    } else {
        "exe"
    };
    format!("{}_{}.{}", sanitize_file_name(&app.id), "setup", ext)
}

fn content_length(curl: &Path, url: &str) -> Option<u64> {
    let output = Command::new(curl)
        .args(["-sIL", "--connect-timeout", "5", "--max-time", "10"])
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut total = None;
    for line in text.lines() {
        if let Some((k, v)) = line.trim().split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                if let Ok(n) = v.trim().parse::<u64>() {
                    if n > 0 {
                        total = Some(n);
                    }
                }
            }
        }
    }
    total
}

fn download_package(app: &StoreApp, tx: &Sender<StoreEvent>) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("FeiHuoLiuXing_Store");
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建下载目录：{}", e))?;
    let dest = dir.join(package_file_name(app));
    let _ = std::fs::remove_file(&dest);
    let url = app.download_url.trim();
    let confirm = if app.silent_args.trim().is_empty() && !is_msi(&dest) {
        "下载完成后将打开安装向导，请按提示完成安装"
    } else {
        "下载完成后将自动静默安装"
    };
    let _ = tx.send(StoreEvent::Stage {
        id: app.id.clone(),
        text: format!("正在下载 {} 安装包… · {}", app.name, confirm),
        progress: Some(0.0),
    });
    if let Some(curl) = curl_path() {
        return download_with_curl(&curl, url, &dest, app, tx);
    }
    download_with_powershell(url, &dest, app, tx)
}

fn download_with_curl(
    curl: &Path,
    url: &str,
    dest: &Path,
    app: &StoreApp,
    tx: &Sender<StoreEvent>,
) -> Result<PathBuf, String> {
    let mut child = Command::new(curl)
        .args(["-L", "--fail", "--silent", "--show-error", "--retry", "2", "--connect-timeout", "20", "-o"])
        .arg(dest)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("无法启动下载工具：{}", e))?;
    // 后台读取 stderr，避免 curl 失败重试时管道写满而阻塞子进程。
    let stderr_pipe = child.stderr.take();
    let stderr_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    // HEAD 探测在部分镜像上较慢，放到后台线程与下载进度并行，不阻塞进度刷新。
    let (head_tx, head_rx) = mpsc::channel();
    {
        let curl_owned = curl.to_path_buf();
        let url_owned = url.to_string();
        std::thread::spawn(move || {
            let _ = head_tx.send(content_length(&curl_owned, &url_owned));
        });
    }
    let mut total: Option<u64> = None;
    let mut last_pct = -1i32;
    let status = loop {
        if total.is_none() {
            if let Ok(len) = head_rx.try_recv() {
                total = len;
            }
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if let Some(total) = total {
                    if let Ok(meta) = std::fs::metadata(dest) {
                        let pct = ((meta.len() as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as i32;
                        if pct != last_pct {
                            last_pct = pct;
                            let _ = tx.send(StoreEvent::Stage {
                                id: app.id.clone(),
                                text: format!("正在下载 {} 安装包… {}%", app.name, pct),
                                progress: Some((pct as f32 / 100.0).min(0.99)),
                            });
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(format!("等待下载进程失败：{}", e));
            }
        }
    };
    let stderr_bytes = stderr_reader.join().unwrap_or_default();
    let err = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
    if !status.success() {
        let _ = std::fs::remove_file(dest);
        let code = status.code().unwrap_or(-1);
        return Err(if err.is_empty() {
            format!("下载 {} 安装包失败（退出码 {}）", app.name, code)
        } else {
            format!("下载 {} 安装包失败（退出码 {}）：{}", app.name, code, err)
        });
    }
    let size = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        let _ = std::fs::remove_file(dest);
        return Err(format!("下载 {} 安装包失败：文件为空", app.name));
    }
    Ok(dest.to_path_buf())
}

fn download_with_powershell(
    url: &str,
    dest: &Path,
    app: &StoreApp,
    tx: &Sender<StoreEvent>,
) -> Result<PathBuf, String> {
    let script = format!(
        "$ProgressPreference='SilentlyContinue'; try {{ Invoke-WebRequest -Uri '{}' -OutFile '{}' -UseBasicParsing; exit 0 }} catch {{ Write-Output $_.Exception.Message; exit 1 }}",
        url.replace('\'', "''"),
        dest.to_string_lossy().replace('\'', "''"),
    );
    let _ = tx.send(StoreEvent::Stage {
        id: app.id.clone(),
        text: format!("正在下载 {} 安装包…", app.name),
        progress: None,
    });
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("无法启动 PowerShell 下载：{}", e))?;
    let size = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    if !output.status.success() || size == 0 {
        let _ = std::fs::remove_file(dest);
        let detail = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return Err(if detail.is_empty() {
            format!("下载 {} 安装包失败", app.name)
        } else {
            format!("下载 {} 安装包失败：{}", app.name, detail)
        });
    }
    Ok(dest.to_path_buf())
}

fn run_installer(app: &StoreApp, dest: &Path) -> Result<String, String> {
    let dir = dest.parent().map(|p| p.to_path_buf());
    if is_msi(dest) {
        let mut c = Command::new("msiexec.exe");
        c.arg("/i").arg(dest).args(["/qn", "/norestart"]);
        c.stdin(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        let status = c
            .status()
            .map_err(|e| format!("启动安装程序失败：{}", e))?;
        let code = status.code().unwrap_or(-1);
        return if code == 0 || code == 3010 || code == 1641 {
            Ok(format!(
                "{} 安装完成{}",
                app.name,
                if code == 3010 { "，重启后生效" } else { "" }
            ))
        } else {
            Err(format!("{} 安装失败（退出码 {}）", app.name, code))
        };
    }
    let mut c = Command::new(dest);
    if let Some(d) = dir {
        c.current_dir(d);
    }
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let silent = app.silent_args.trim().to_string();
    if silent.is_empty() {
        c.creation_flags(CREATE_NO_WINDOW);
        c.spawn()
            .map_err(|e| format!("启动 {} 安装程序失败：{}", app.name, e))?;
        return Ok(format!("已启动 {} 安装程序，请按向导完成安装", app.name));
    }
    c.raw_arg(&silent);
    c.creation_flags(CREATE_NO_WINDOW);
    let status = c
        .status()
        .map_err(|e| format!("启动 {} 安装程序失败：{}", app.name, e))?;
    let code = status.code().unwrap_or(-1);
    if code == 0 || code == 3010 || code == 1641 {
        Ok(format!(
            "{} 安装完成{}",
            app.name,
            if code == 3010 { "，重启后生效" } else { "" }
        ))
    } else {
        Err(format!("{} 安装失败（退出码 {}）", app.name, code))
    }
}

#[cfg(test)]
mod tests {
    use super::parse_upgrade_output;

    #[test]
    fn catalog_is_consistent() {
        let apps = super::catalog();
        let cats = super::categories();
        assert!(apps.len() >= 85);
        for a in &apps {
            assert!(
                cats.contains(&a.category.as_str()),
                "未知分类 {} ({})",
                a.category,
                a.id
            );
            assert!(!a.id.trim().is_empty());
            assert!(!a.winget.trim().is_empty() || !a.download_url.trim().is_empty());
        }
        let mut ids: Vec<&str> = apps.iter().map(|a| a.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), apps.len());
    }

    #[test]
    fn parses_chinese_upgrade_table() {
        let out = "名称                 ID                      版本          可用        源\n\
                   ------------------------------------------------------------------------------\n\
                   Google Chrome        Google.Chrome           120.0.6099.1  120.0.6099.5 winget\n\
                   Mozilla Firefox      Mozilla.Firefox         121.0         122.0       winget\n";
        let wanted = vec!["google.chrome".to_string(), "mozilla.firefox".to_string()];
        let map = parse_upgrade_output(out, &wanted);
        assert_eq!(map.len(), 2);
        let chrome = map.get("google.chrome").unwrap();
        assert_eq!(chrome.current, "120.0.6099.1");
        assert_eq!(chrome.available, "120.0.6099.5");
        let ff = map.get("mozilla.firefox").unwrap();
        assert_eq!(ff.current, "121.0");
        assert_eq!(ff.available, "122.0");
    }

    #[test]
    fn parses_english_table_and_ignores_unknown_version() {
        let out = "Name                 Id                        Version       Available   Source\n\
                   -------------------------------------------------------------------------------\n\
                   7-Zip                IgorPavlov.7zip           未知          24.09       winget\n\
                   VLC media player     VideoLAN.VLC              3.0.20        3.0.21      winget\n";
        let wanted = vec!["igorpavlov.7zip".to_string(), "videolan.vlc".to_string()];
        let map = parse_upgrade_output(out, &wanted);
        assert_eq!(map.len(), 1);
        let vlc = map.get("videolan.vlc").unwrap();
        assert_eq!(vlc.current, "3.0.20");
        assert_eq!(vlc.available, "3.0.21");
    }

    #[test]
    fn parses_truncated_id_and_ansi() {
        let out = "\u{1b}[32mGoogle.Chro…        120.0   121.0   winget\u{1b}[0m\n";
        let wanted = vec!["google.chrome".to_string()];
        let map = parse_upgrade_output(out, &wanted);
        let chrome = map.get("google.chrome").unwrap();
        assert_eq!(chrome.available, "121.0");
    }
}
