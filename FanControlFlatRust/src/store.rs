use crate::uninstall::InstalledApp;
use crate::win;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const STORE_JSON: &str = include_str!("../resources/store.json");
/// 下载安装包时使用的浏览器 UA。部分高校镜像会拒绝 curl / PowerShell 的默认 UA 并直接返回 403。
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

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
    /// 备用下载镜像（按顺序尝试），与 sha256 配合校验。
    #[serde(default)]
    pub mirrors: Vec<String>,
    /// 安装包 SHA256（小写十六进制）。配置后下载完成会校验，不一致则丢弃并换下一个下载源。
    #[serde(default)]
    pub sha256: String,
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

pub fn catalog_subtitle() -> String {
    "精选软件与热门 AI 智能体 · 一键安装 · 自动识别已安装状态与版本更新".to_string()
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
    let winget = resolve_winget();
    let mut winget_error: Option<String> = None;
    if let Some(winget) = winget.as_deref() {
        if !app.winget.trim().is_empty() {
            match install_with_winget(winget, app, tx) {
                Ok(msg) => return Ok(msg),
                // winget 失败常见于下载阶段（例如镜像返回 403），此时若有备用下载源（winget 清单直链、store.json 镜像、直链）就继续兜底。
                Err(e) => winget_error = Some(e),
            }
        }
    }

    let sources = backup_sources(winget.as_deref(), app);
    if !sources.is_empty() {
        if winget_error.is_some() {
            let _ = tx.send(StoreEvent::Stage {
                id: app.id.clone(),
                text: format!("winget 安装失败，正在切换备用下载源重试 {}…", app.name),
                progress: None,
            });
        }
        return match install_from_sources(app, tx, &sources) {
            Ok(msg) => Ok(match winget_error {
                Some(_) => format!("{}（winget 下载失败，已自动改用备用下载源）", msg),
                None => msg,
            }),
            Err(e) => Err(match winget_error {
                Some(w) => format!("{}；备用下载源也失败：{}", w, e),
                None => e,
            }),
        };
    }
    if let Some(e) = winget_error {
        return Err(e);
    }
    if !app.homepage.trim().is_empty() {
        if win::shell_execute("open", &app.homepage, "", "", win::SW_SHOWNORMAL) {
            return Ok(format!("已打开 {} 官网下载页，请在浏览器中下载安装", app.name));
        }
        return Err(format!("无法打开 {} 官网", app.homepage));
    }
    Err(format!("{} 暂无可用的安装方式", app.name))
}

/// 下载安装包并静默/向导安装，返回安装结果文案。
fn install_from_sources(
    app: &StoreApp,
    tx: &Sender<StoreEvent>,
    sources: &[DownloadSource],
) -> Result<String, String> {
    let (dest, _src) = download_package(app, tx, sources)?;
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
    result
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
        let (ok, message) = match run_upgrade(&app, &tx) {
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

fn run_upgrade(app: &StoreApp, tx: &Sender<StoreEvent>) -> Result<String, String> {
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
    let winget_error = if detail.is_empty() {
        format!("winget 更新 {} 失败（退出码 {}）", app.name, code)
    } else {
        format!("winget 更新 {} 失败（退出码 {}）：{}", app.name, code, detail)
    };
    // winget 只在下载阶段失败（镜像 403 / 超时等）时才走备用源；其他失败（如已是最新版）直接返回原错误。
    if !is_download_failure(code, &output) {
        return Err(winget_error);
    }
    // winget 清单中的安装包地址始终指向待升级到的新版本，因此升级兜底只用清单里的直链，
    // 不使用 store.json 里会锁定旧版本的直链。
    let sources = winget_show_sources(&winget, app.winget.trim());
    if sources.is_empty() {
        return Err(winget_error);
    }
    let _ = tx.send(StoreEvent::Stage {
        id: app.id.clone(),
        text: format!("winget 下载失败，正在改用备用下载源更新 {}…", app.name),
        progress: None,
    });
    match install_from_sources(app, tx, &sources) {
        Ok(msg) => Ok(format!("{}（winget 下载失败，已自动改用备用下载源）", msg)),
        Err(e) => Err(format!("{}；备用下载源也失败：{}", winget_error, e)),
    }
}

/// 判断 winget 失败是否由下载/网络问题引起（镜像拒绝访问、超时、无法连接等）。
fn is_download_failure(code: i32, output: &str) -> bool {
    let u = code as u32;
    // 常见网络类 HRESULT：HTTP 403/404/5xx、DNS 解析失败、连接超时/被重置。
    if matches!(
        u,
        0x8019_0193 | 0x8019_0194 | 0x8019_0195 | 0x8007_2ee7 | 0x8007_2ee2 | 0x8007_2ee4 | 0x8007_2efd
    ) {
        return true;
    }
    let low = output.to_lowercase();
    [
        "download failed",
        "failed to download",
        "failed when downloading",
        "下载失败",
        "无法下载",
        "0x8019019",
        "0x80072e",
        "forbidden",
        "timed out",
        "timeout",
        "超时",
    ]
    .iter()
    .any(|k| low.contains(k))
}

/// 一个可下载的安装包来源：地址 + 期望的 SHA256（可为空，表示无官方校验值）。
#[derive(Clone, Debug, PartialEq)]
struct DownloadSource {
    url: String,
    sha256: String,
}

impl DownloadSource {
    fn new(url: &str, sha256: &str) -> Self {
        Self {
            url: url.trim().to_string(),
            sha256: sha256.trim().to_lowercase(),
        }
    }
}

/// 收集备用下载源：优先 winget 清单里的官方直链（带 SHA256），其次是 store.json 的镜像与直链。
fn backup_sources(winget: Option<&Path>, app: &StoreApp) -> Vec<DownloadSource> {
    let mut out: Vec<DownloadSource> = Vec::new();
    if let Some(winget) = winget {
        if !app.winget.trim().is_empty() {
            out.extend(winget_show_sources(winget, app.winget.trim()));
        }
    }
    let app_hash = app.sha256.trim().to_lowercase();
    for m in &app.mirrors {
        out.push(DownloadSource::new(m, &app_hash));
    }
    if !app.download_url.trim().is_empty() {
        out.push(DownloadSource::new(&app.download_url, &app_hash));
    }
    dedup_sources(out)
}

fn dedup_sources(list: Vec<DownloadSource>) -> Vec<DownloadSource> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for s in list {
        if s.url.is_empty() {
            continue;
        }
        if seen.insert(s.url.to_lowercase()) {
            out.push(s);
        }
    }
    out
}

/// 执行 `winget show` 并解析清单中的安装包地址与 SHA256。
fn winget_show_sources(winget: &Path, winget_id: &str) -> Vec<DownloadSource> {
    let Ok((code, output)) = run_winget(
        winget,
        &[
            "show",
            "--id",
            winget_id,
            "-e",
            "--accept-source-agreements",
            "--disable-interactivity",
        ],
        Duration::from_secs(45),
    ) else {
        return Vec::new();
    };
    if code != 0 {
        return Vec::new();
    }
    parse_winget_show_sources(&output)
}

fn split_field(line: &str) -> Option<(&str, &str)> {
    let idx = line.find(|c| c == '：' || c == ':')?;
    let sep_len = line[idx..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
    Some((&line[..idx], &line[idx + sep_len..]))
}

fn is_package_url(url: &str) -> bool {
    let low = url.trim().to_lowercase();
    if !(low.starts_with("http://") || low.starts_with("https://")) {
        return false;
    }
    let path = low.split('?').next().unwrap_or("").split('#').next().unwrap_or("");
    path.ends_with(".msi") || path.ends_with(".exe")
}

/// 取 URL 路径最后一段（去掉查询串与锚点），保留原始大小写。
fn url_base_name(url: &str) -> String {
    let path = url.split('?').next().unwrap_or("").split('#').next().unwrap_or("");
    path.rsplit(|c| c == '/' || c == '\\').next().unwrap_or("").to_string()
}

fn host_of(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url);
    rest.split('/').next().unwrap_or(rest).to_string()
}

/// 从 `winget show` 文本中提取可直接下载的安装包地址与 SHA256。
///
/// 输出随系统语言变化（中文「安装程序 URL」/ 英文 "Installer Url"），这里按关键字包含关系匹配。
fn parse_winget_show_sources(output: &str) -> Vec<DownloadSource> {
    let mut out: Vec<DownloadSource> = Vec::new();
    let mut installer_type = String::new();
    for raw in output.lines() {
        let line = strip_ansi(raw);
        let trimmed = line.trim();
        let Some((key, value)) = split_field(trimmed) else {
            continue;
        };
        let key_low = key.trim().to_lowercase();
        let val = value.trim();
        if key_low.contains("安装程序类型") || key_low.contains("installer type") {
            installer_type = val.to_lowercase();
            continue;
        }
        if key_low.contains("安装程序 url") || key_low.contains("installer url") {
            let url = val.trim_matches(|c| c == '"' || c == '\'').to_string();
            if !is_package_url(&url) {
                continue;
            }
            // msix/appx 等类型无法用 msiexec / 直接运行安装包的方式静默安装，跳过。
            if ["msix", "msixbundle", "appx", "appxbundle", "msstore", "zip", "portable"]
                .contains(&installer_type.as_str())
            {
                continue;
            }
            out.push(DownloadSource::new(&url, ""));
            continue;
        }
        if key_low.contains("安装程序 sha256") || key_low.contains("installer sha256") {
            let hash = val.trim().trim_start_matches("0x").to_lowercase();
            if hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
                if let Some(last) = out.last_mut() {
                    if last.sha256.is_empty() {
                        last.sha256 = hash;
                    }
                }
            }
        }
    }
    out
}

/// 判断下载到的文件是否是网页（部分下载站会以 200 返回镜像选择页而不是安装包）。
fn looks_like_html(path: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 512];
    let Ok(n) = f.read(&mut buf) else {
        return false;
    };
    let head = String::from_utf8_lossy(&buf[..n]).trim_start().to_lowercase();
    head.starts_with("<!doctype html")
        || head.starts_with("<html")
        || head.starts_with("<?xml")
        || head.contains("<head>")
        || head.contains("<body")
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// 从镜像选择页 HTML 中提取指向安装包的直链，只保留与 `file_hint` 同名的文件（file_hint 为空则不过滤）。
fn extract_package_links(html: &str, file_hint: &str) -> Vec<String> {
    let hint = file_hint.trim().to_lowercase();
    let bytes = html.as_bytes();
    let lower: Vec<u8> = bytes.iter().map(|b| b.to_ascii_lowercase()).collect();
    let mut out: Vec<String> = Vec::new();
    let mut from = 0usize;
    while from < bytes.len() {
        let n1 = find_bytes(&lower[from..], b"http://");
        let n2 = find_bytes(&lower[from..], b"https://");
        let Some(rel) = [n1, n2].into_iter().flatten().min() else {
            break;
        };
        let start = from + rel;
        let mut end = start;
        while end < bytes.len() {
            let c = bytes[end];
            if c == b'"' || c == b'\'' || c == b'<' || c == b'>' || c == b'\\' || c.is_ascii_whitespace() || c == b')' {
                break;
            }
            end += 1;
        }
        from = end.max(start + 1);
        let url = html[start..end].trim_end_matches(|c: char| matches!(c, ',' | ';' | '.' | ']' | '}'));
        if !is_package_url(url) {
            continue;
        }
        if !hint.is_empty() && url_base_name(url).to_lowercase() != hint {
            continue;
        }
        if !out.iter().any(|u| u.eq_ignore_ascii_case(url)) {
            out.push(url.to_string());
        }
    }
    out
}

struct Sha256 {
    state: [u32; 8],
    block: [u8; 64],
    block_len: usize,
    total_len: u64,
}

impl Sha256 {
    fn new() -> Self {
        Sha256 {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            block: [0u8; 64],
            block_len: 0,
            total_len: 0,
        }
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
            0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
            0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
            0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
            0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
            0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
            0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
        ];
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.block_len > 0 {
            let take = (64 - self.block_len).min(data.len());
            self.block[self.block_len..self.block_len + take].copy_from_slice(&data[..take]);
            self.block_len += take;
            data = &data[take..];
            if self.block_len == 64 {
                let block = self.block;
                Self::compress(&mut self.state, &block);
                self.block_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            Self::compress(&mut self.state, &block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.block[..data.len()].copy_from_slice(data);
            self.block_len = data.len();
        }
    }

    fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.update(&[0x80]);
        while self.block_len != 56 {
            self.update(&[0u8]);
        }
        self.update(&bit_len.to_be_bytes());
        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

#[cfg(test)]
fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

fn sha256_file(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(h.finalize().iter().map(|b| format!("{:02x}", b)).collect())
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

fn package_file_name(app: &StoreApp, url: &str) -> String {
    if !app.file_name.trim().is_empty() {
        return sanitize_file_name(app.file_name.trim());
    }
    let base = url.split('?').next().unwrap_or("").to_string();
    let seg = base
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or("")
        .to_string();
    let low = seg.to_lowercase();
    if low.ends_with(".exe") || low.ends_with(".msi") {
        return sanitize_file_name(&seg);
    }
    let ext = if url.to_lowercase().contains(".msi") {
        "msi"
    } else {
        "exe"
    };
    format!("{}_{}.{}", sanitize_file_name(&app.id), "setup", ext)
}

fn content_length(curl: &Path, url: &str) -> Option<u64> {
    let output = Command::new(curl)
        .args(["-sIL", "-A", BROWSER_UA, "--connect-timeout", "5", "--max-time", "10"])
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

/// 依次尝试所有下载源：下载 → 排除网页/空文件 → 校验 SHA256 → 返回可安装的本地文件。
///
/// 若某个源返回的是镜像选择网页（如 get.videolan.org），会把网页里同文件名的安装包直链追加到候选队列继续尝试。
fn download_package(
    app: &StoreApp,
    tx: &Sender<StoreEvent>,
    sources: &[DownloadSource],
) -> Result<(PathBuf, DownloadSource), String> {
    let dir = std::env::temp_dir().join("FeiHuoLiuXing_Store");
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建下载目录：{}", e))?;
    let curl = curl_path();
    let mut queue: Vec<DownloadSource> = dedup_sources(sources.to_vec());
    let mut tried: HashSet<String> = HashSet::new();
    let mut errors: Vec<String> = Vec::new();
    let mut idx = 0usize;
    while idx < queue.len() {
        let src = queue[idx].clone();
        idx += 1;
        if !tried.insert(src.url.to_lowercase()) {
            continue;
        }
        let dest = dir.join(package_file_name(app, &src.url));
        let _ = std::fs::remove_file(&dest);
        let confirm = if app.silent_args.trim().is_empty() && !is_msi(&dest) {
            "下载完成后将打开安装向导，请按提示完成安装"
        } else {
            "下载完成后将自动静默安装"
        };
        let total = queue.len();
        let _ = tx.send(StoreEvent::Stage {
            id: app.id.clone(),
            text: if total > 1 {
                format!("正在下载 {} 安装包（第 {}/{} 个下载源）… · {}", app.name, idx, total, confirm)
            } else {
                format!("正在下载 {} 安装包… · {}", app.name, confirm)
            },
            progress: Some(0.0),
        });
        let res = match &curl {
            Some(curl) => download_with_curl(curl, &src.url, &dest, app, tx),
            None => download_with_powershell(&src.url, &dest, app, tx),
        };
        if let Err(e) = res {
            let _ = std::fs::remove_file(&dest);
            errors.push(format!("{}：{}", host_of(&src.url), e));
            continue;
        }
        let size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
        if size == 0 {
            let _ = std::fs::remove_file(&dest);
            errors.push(format!("{}：文件为空", host_of(&src.url)));
            continue;
        }
        if looks_like_html(&dest) {
            let html = std::fs::read_to_string(&dest).unwrap_or_default();
            let _ = std::fs::remove_file(&dest);
            let hint = url_base_name(&src.url);
            let links = extract_package_links(&html, &hint);
            if links.is_empty() {
                errors.push(format!("{}：返回的是网页而不是安装包", host_of(&src.url)));
            }
            for link in links {
                queue.push(DownloadSource::new(&link, &src.sha256));
            }
            continue;
        }
        if !src.sha256.is_empty() {
            match sha256_file(&dest) {
                Some(actual) if actual == src.sha256 => {}
                Some(actual) => {
                    let _ = std::fs::remove_file(&dest);
                    errors.push(format!(
                        "{}：SHA256 校验不一致（实际 {}…）",
                        host_of(&src.url),
                        &actual[..16.min(actual.len())]
                    ));
                    continue;
                }
                None => {
                    let _ = std::fs::remove_file(&dest);
                    errors.push(format!("{}：无法校验安装包", host_of(&src.url)));
                    continue;
                }
            }
        }
        return Ok((dest, src));
    }
    if errors.is_empty() {
        Err(format!("没有可用的 {} 下载源", app.name))
    } else {
        Err(format!("下载 {} 安装包失败（{}）", app.name, errors.join("；")))
    }
}

fn download_with_curl(
    curl: &Path,
    url: &str,
    dest: &Path,
    app: &StoreApp,
    tx: &Sender<StoreEvent>,
) -> Result<PathBuf, String> {
    let mut child = Command::new(curl)
        .args([
            "-L",
            "--fail",
            "--silent",
            "--show-error",
            "--retry",
            "2",
            "--max-redirs",
            "10",
            "-A",
            BROWSER_UA,
            "--connect-timeout",
            "20",
            "-o",
        ])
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
        // MSI 默认按“所有用户”安装，缺少管理员权限会直接报 1925，这里提前给出明确提示（程序正常启动时会自我提权）。
        if !win::is_elevated() {
            return Err(format!(
                "安装 {} 需要管理员权限，请以管理员身份运行飞火流星后重试",
                app.name
            ));
        }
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
    use super::*;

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

    #[test]
    fn sha256_matches_standard_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        // 跨越多个 64 字节分块，验证流式 update 与 padding 边界。
        let long = vec![b'a'; 1000];
        let digest = sha256_hex(&long);
        assert_eq!(digest.len(), 64);
        let mut h = Sha256::new();
        for chunk in long.chunks(7) {
            h.update(chunk);
        }
        let streamed: String = h.finalize().iter().map(|b| format!("{:02x}", b)).collect();
        assert_eq!(streamed, digest);
    }

    #[test]
    fn sha256_file_reads_from_disk() {
        let path = std::env::temp_dir().join(format!("fhlx_sha256_test_{}.txt", std::process::id()));
        std::fs::write(&path, b"abc").unwrap();
        let digest = sha256_file(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            digest.as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
    }

    #[test]
    fn parses_winget_show_installer() {
        let out = include_str!("testdata_winget_show_vlc.txt");
        let sources = parse_winget_show_sources(out);
        assert_eq!(sources.len(), 1);
        assert_eq!(
            sources[0].url,
            "https://download.videolan.org/pub/videolan/vlc/3.0.24/win64/vlc-3.0.24-win64.msi"
        );
        assert_eq!(
            sources[0].sha256,
            "22172095ce4c2d5f5b600bb4c142d78105db29a77fa59a931941876f3b20f6d0"
        );
    }

    #[test]
    fn skips_msix_installers_in_winget_show() {
        let out = "Found App [Vendor.App]\n安装：\n  安装程序类型： msixbundle\n  安装程序 URL： https://example.com/app.msixbundle\n  安装程序 SHA256： 1111111111111111111111111111111111111111111111111111111111111111\n";
        assert!(parse_winget_show_sources(out).is_empty());
    }

    #[test]
    fn extracts_same_name_package_links_from_mirror_page() {
        let html = r#"<html><head>
            <meta http-equiv="refresh" content="5;URL='https://mirrors.tuna.tsinghua.edu.cn/videolan-ftp/vlc/3.0.24/win64/vlc-3.0.24-win64.msi'" />
            </head><body>
            <a href="https://mirrors.tuna.tsinghua.edu.cn/videolan-ftp/vlc/3.0.24/win64/vlc-3.0.24-win64.msi">tuna</a>
            <a href='https://mirror.nju.edu.cn/videolan-ftp/vlc/3.0.24/win64/vlc-3.0.24-win64.msi'>nju</a>
            <a href="https://mirrors.ustc.edu.cn/videolan-ftp/vlc/3.0.24/win64/vlc-3.0.24-win64.msi">ustc</a>
            <a href="https://example.com/other-tool.msi">other</a>
            <a href="https://www.videolan.org/thank_you.html">thanks</a>
            </body></html>"#;
        let links = extract_package_links(html, "vlc-3.0.24-win64.msi");
        assert_eq!(
            links,
            vec![
                "https://mirrors.tuna.tsinghua.edu.cn/videolan-ftp/vlc/3.0.24/win64/vlc-3.0.24-win64.msi",
                "https://mirror.nju.edu.cn/videolan-ftp/vlc/3.0.24/win64/vlc-3.0.24-win64.msi",
                "https://mirrors.ustc.edu.cn/videolan-ftp/vlc/3.0.24/win64/vlc-3.0.24-win64.msi",
            ]
        );
    }

    #[test]
    fn detects_html_instead_of_installer() {
        let dir = std::env::temp_dir().join("fhlx_store_tests");
        std::fs::create_dir_all(&dir).unwrap();
        let html_path = dir.join("page.msi");
        std::fs::write(&html_path, "  <!DOCTYPE html>\n<html lang=\"en\"></html>").unwrap();
        let bin_path = dir.join("pkg.msi");
        std::fs::write(&bin_path, [0xD0u8, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]).unwrap();
        assert!(looks_like_html(&html_path));
        assert!(!looks_like_html(&bin_path));
        let _ = std::fs::remove_file(&html_path);
        let _ = std::fs::remove_file(&bin_path);
    }

    #[test]
    fn classifies_download_failures() {
        let output_403 = "已成功生成安装程序... 0x80190193 : Forbidden (403).";
        assert!(is_download_failure(-2145844845, output_403));
        assert!(is_download_failure(0x8019_0193u32 as i32, ""));
        assert!(is_download_failure(
            -1,
            "Downloading https://download.videolan.org/...\nDownload failed"
        ));
        assert!(!is_download_failure(0, ""));
        assert!(!is_download_failure(
            -1978335189,
            "没有可用的升级：已安装最新版本"
        ));
    }

    #[test]
    fn backup_sources_prefer_store_mirrors_and_dedup() {
        let mut app = super::catalog()
            .into_iter()
            .find(|a| a.id == "vlc")
            .expect("store.json 应包含 vlc");
        assert_eq!(app.winget, "VideoLAN.VLC");
        assert_eq!(app.mirrors.len(), 4);
        assert_eq!(
            app.sha256,
            "22172095ce4c2d5f5b600bb4c142d78105db29a77fa59a931941876f3b20f6d0"
        );
        // 传入不存在的 winget 路径，验证清单来源获取失败时仍能退回 store.json 的镜像与直链。
        app.mirrors.push(app.download_url.clone());
        let sources = backup_sources(Some(Path::new("Z:\\no_such_dir\\winget.exe")), &app);
        assert_eq!(sources.len(), 5);
        assert!(sources[0].url.contains("mirrors.ustc.edu.cn"));
        assert!(sources
            .iter()
            .all(|s| s.sha256 == app.sha256 && !s.url.is_empty()));
        assert_eq!(
            sources.iter().filter(|s| s.url == app.download_url).count(),
            1
        );
        let mut dup = sources.clone();
        dup.push(sources[0].clone());
        assert_eq!(dedup_sources(dup).len(), sources.len());
    }

    /// 联网实测：真实走一遍「winget 清单直链 → store 镜像」的备用下载与 SHA256 校验（约 60MB，默认忽略）。
    #[test]
    #[ignore = "需要联网下载约 60MB 的 VLC 安装包"]
    fn live_vlc_fallback_download_and_verify() {
        let app = super::catalog()
            .into_iter()
            .find(|a| a.id == "vlc")
            .expect("store.json 应包含 vlc");
        let winget = super::resolve_winget();
        let sources = backup_sources(winget.as_deref(), &app);
        assert!(!sources.is_empty(), "应至少存在 store.json 配置的镜像源");
        let (tx, rx) = std::sync::mpsc::channel();
        let (dest, used) = download_package(&app, &tx, &sources).expect("备用下载源应能下载到 VLC 安装包");
        assert_eq!(sha256_file(&dest).as_deref(), Some(app.sha256.as_str()));
        // 打印实际命中的下载源，便于确认 403 的官方源被跳过。
        let mut stages = Vec::new();
        while let Ok(super::StoreEvent::Stage { text, .. }) = rx.try_recv() {
            stages.push(text);
        }
        eprintln!("命中的下载源: {}", used.url);
        eprintln!("下载阶段 {} 条，示例: {:?}", stages.len(), stages.first());
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn package_file_name_uses_source_url_when_app_has_none() {
        let app = StoreApp {
            id: "demo".to_string(),
            name: "Demo".to_string(),
            publisher: String::new(),
            category: "全部".to_string(),
            size: String::new(),
            desc: String::new(),
            homepage: String::new(),
            download_url: String::new(),
            file_name: String::new(),
            silent_args: String::new(),
            mirrors: Vec::new(),
            sha256: String::new(),
            winget: "Vendor.Demo".to_string(),
            keywords: Vec::new(),
            color: String::new(),
        };
        assert_eq!(
            package_file_name(&app, "https://example.com/files/demo-setup-1.2.msi?x=1"),
            "demo-setup-1.2.msi"
        );
        assert_eq!(
            package_file_name(&app, "https://example.com/download?id=1"),
            "demo_setup.exe"
        );
    }
}
