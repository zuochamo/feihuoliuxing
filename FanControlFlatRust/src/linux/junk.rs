//! Linux 版垃圾清理：临时文件、浏览器缓存、APT 缓存、崩溃日志与回收站。
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum JunkKind {
    Temp,
    BrowserCache,
    WinUpdate,
    Reports,
    RecycleBin,
}

pub const ALL_KINDS: [JunkKind; 5] = [
    JunkKind::Temp,
    JunkKind::BrowserCache,
    JunkKind::WinUpdate,
    JunkKind::Reports,
    JunkKind::RecycleBin,
];

impl JunkKind {
    pub fn index(self) -> usize {
        match self {
            JunkKind::Temp => 0,
            JunkKind::BrowserCache => 1,
            JunkKind::WinUpdate => 2,
            JunkKind::Reports => 3,
            JunkKind::RecycleBin => 4,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            JunkKind::Temp => "系统临时文件",
            JunkKind::BrowserCache => "浏览器缓存",
            JunkKind::WinUpdate => "APT 软件包缓存",
            JunkKind::Reports => "崩溃转储与日志",
            JunkKind::RecycleBin => "回收站",
        }
    }

    pub fn desc(self) -> &'static str {
        match self {
            JunkKind::Temp => "系统和应用程序运行时产生的临时文件，位于 /tmp、/var/tmp 与 ~/.cache/tmp",
            JunkKind::BrowserCache => "Chrome、Chromium、Firefox、Edge、Brave 等浏览器的网页与着色器缓存，不影响书签、密码和登录状态",
            JunkKind::WinUpdate => "APT 下载的 .deb 软件包缓存，清理后下次安装时会按需重新下载",
            JunkKind::Reports => "系统崩溃转储（/var/crash）与用户级崩溃记录",
            JunkKind::RecycleBin => "已删除并暂存在回收站中的文件，清空后无法恢复",
        }
    }

    pub fn default_selected(self) -> bool {
        !matches!(self, JunkKind::RecycleBin)
    }
}

#[derive(Clone)]
pub struct JunkCategory {
    pub kind: JunkKind,
    pub bytes: u64,
    pub files: usize,
    pub locations: Vec<String>,
}

pub enum JunkEvent {
    Category(JunkCategory),
    ScanDone,
    Progress {
        text: String,
        done: usize,
        total: usize,
    },
    CleanDone(CleanReport),
}

#[derive(Clone, Default)]
pub struct CleanReport {
    pub bytes: u64,
    pub removed_files: usize,
    pub removed_dirs: usize,
    pub failed: usize,
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn existing_dirs(list: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in list {
        if p.is_dir() && seen.insert(p.clone()) {
            out.push(p);
        }
    }
    out
}

/// 可清理目录（清理其内容，保留目录本身）
fn kind_dirs(kind: JunkKind) -> Vec<PathBuf> {
    let h = home();
    match kind {
        JunkKind::Temp => existing_dirs(vec![
            PathBuf::from("/tmp"),
            PathBuf::from("/var/tmp"),
            h.join(".cache/tmp"),
        ]),
        JunkKind::BrowserCache => existing_dirs(vec![
            h.join(".cache/google-chrome"),
            h.join(".cache/chromium"),
            h.join(".config/chromium/Default/Cache"),
            h.join(".cache/mozilla/firefox"),
            h.join(".cache/BraveSoftware"),
            h.join(".cache/microsoft-edge"),
            h.join(".cache/vivaldi"),
            h.join(".cache/opera"),
        ]),
        JunkKind::WinUpdate => Vec::new(),
        JunkKind::Reports => existing_dirs(vec![PathBuf::from("/var/crash"), h.join(".cache/systemd/coredump")]),
        JunkKind::RecycleBin => existing_dirs(vec![
            h.join(".local/share/Trash/files"),
            h.join(".local/share/Trash/info"),
        ]),
    }
}

fn dir_stats(root: &Path, files: &mut usize, bytes: &mut u64) {
    if let Ok(rd) = fs::read_dir(root) {
        for e in rd.flatten() {
            let p = e.path();
            let Ok(meta) = fs::symlink_metadata(&p) else { continue };
            if meta.is_dir() {
                dir_stats(&p, files, bytes);
            } else {
                *files += 1;
                *bytes += meta.len();
            }
        }
    }
}

fn apt_archive_files() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir("/var/cache/apt/archives") {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().map(|x| x == "deb").unwrap_or(false) && p.is_file() {
                out.push(p);
            }
        }
    }
    out
}

fn scan_kind(kind: JunkKind) -> JunkCategory {
    let mut bytes = 0u64;
    let mut files = 0usize;
    let mut locations = Vec::new();
    if kind == JunkKind::WinUpdate {
        let list = apt_archive_files();
        for p in &list {
            if let Ok(m) = fs::metadata(p) {
                bytes += m.len();
                files += 1;
            }
        }
        if !list.is_empty() {
            locations.push("/var/cache/apt/archives".to_string());
        }
    } else {
        for d in kind_dirs(kind) {
            let mut f = 0;
            let mut b = 0;
            dir_stats(&d, &mut f, &mut b);
            if f > 0 {
                locations.push(d.to_string_lossy().to_string());
            }
            files += f;
            bytes += b;
        }
    }
    JunkCategory { kind, bytes, files, locations }
}

pub fn scan(tx: Sender<JunkEvent>) {
    for kind in ALL_KINDS {
        let cat = scan_kind(kind);
        if tx.send(JunkEvent::Category(cat)).is_err() {
            return;
        }
    }
    let _ = tx.send(JunkEvent::ScanDone);
}

fn clean_dir_contents(root: &Path, out: &mut CleanReport) {
    let Ok(rd) = fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(meta) = fs::symlink_metadata(&p) else { continue };
        if meta.is_dir() {
            match fs::remove_dir_all(&p) {
                Ok(_) => {
                    out.removed_dirs += 1;
                    out.bytes += meta.len();
                }
                Err(_) => out.failed += 1,
            }
        } else {
            let size = meta.len();
            match fs::remove_file(&p) {
                Ok(_) => {
                    out.removed_files += 1;
                    out.bytes += size;
                }
                Err(_) => out.failed += 1,
            }
        }
    }
}

pub fn clean(categories: Vec<JunkCategory>, tx: Sender<JunkEvent>) {
    let total: usize = categories.iter().map(|c| c.files.max(1)).sum();
    let mut done = 0usize;
    let mut report = CleanReport::default();
    for cat in &categories {
        let _ = tx.send(JunkEvent::Progress {
            text: format!("正在清理 {}…", cat.kind.name()),
            done,
            total: total.max(1),
        });
        if cat.kind == JunkKind::WinUpdate {
            for p in apt_archive_files() {
                let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                match fs::remove_file(&p) {
                    Ok(_) => {
                        report.removed_files += 1;
                        report.bytes += size;
                    }
                    Err(_) => report.failed += 1,
                }
            }
        } else if cat.kind == JunkKind::Temp {
            // /tmp 下只清理当前用户可删除的文件，避免误删系统套接字目录
            for d in kind_dirs(cat.kind) {
                if d == Path::new("/tmp") || d == Path::new("/var/tmp") {
                    let Ok(rd) = fs::read_dir(&d) else { continue };
                    for e in rd.flatten() {
                        let p = e.path();
                        let name = e.file_name().to_string_lossy().to_string();
                        // 跳过正在使用的 X11 / Wayland / systemd 套接字与目录
                        if name.starts_with(".X11-unix") || name.starts_with(".XIM-unix") || name.starts_with("systemd-") || name.starts_with("snap-private-tmp") || name == "snap-private-tmp" {
                            continue;
                        }
                        let Ok(meta) = fs::symlink_metadata(&p) else { continue };
                        if meta.is_dir() {
                            if fs::remove_dir_all(&p).is_ok() {
                                report.removed_dirs += 1;
                            } else {
                                report.failed += 1;
                            }
                        } else if fs::remove_file(&p).is_ok() {
                            report.removed_files += 1;
                        } else {
                            report.failed += 1;
                        }
                    }
                } else {
                    clean_dir_contents(&d, &mut report);
                }
            }
        } else {
            for d in kind_dirs(cat.kind) {
                clean_dir_contents(&d, &mut report);
            }
        }
        done += cat.files.max(1);
    }
    let _ = tx.send(JunkEvent::Progress {
        text: "清理完成".to_string(),
        done: total,
        total: total.max(1),
    });
    let _ = tx.send(JunkEvent::CleanDone(report));
}
