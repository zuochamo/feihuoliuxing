use crate::win;
use std::collections::HashSet;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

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
            JunkKind::WinUpdate => "Windows 更新缓存",
            JunkKind::Reports => "错误报告与崩溃转储",
            JunkKind::RecycleBin => "回收站",
        }
    }

    pub fn desc(self) -> &'static str {
        match self {
            JunkKind::Temp => "系统和应用程序运行时产生的临时文件，位于 %TEMP% 与 Windows\\Temp",
            JunkKind::BrowserCache => "Chrome、Edge、Brave、Firefox 等浏览器的网页与着色器缓存，不影响书签、密码和登录状态",
            JunkKind::WinUpdate => "系统更新下载的安装包缓存，清理后需要时 Windows 会自动重新下载",
            JunkKind::Reports => "Windows 错误报告、程序崩溃转储与内存转储文件",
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

#[derive(Default)]
struct CleanStats {
    bytes: u64,
    removed_files: usize,
    removed_dirs: usize,
    failed: usize,
}

struct Targets {
    dirs: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

fn system_root() -> PathBuf {
    PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string()))
}

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var(var)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
}

fn dedupe_paths(list: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in list {
        let key = p.to_string_lossy().to_lowercase();
        if seen.insert(key) {
            out.push(p);
        }
    }
    out
}

fn user_profile_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(p) = env_path("USERPROFILE") {
        out.push(p);
    }
    if let Ok(rd) = fs::read_dir("C:\\Users") {
        for e in rd.flatten() {
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                out.push(e.path());
            }
        }
    }
    dedupe_paths(out)
}

fn is_reparse(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn collect_chromium_caches(base: &Path, out: &mut Vec<PathBuf>) {
    for sub in ["ShaderCache", "GrShaderCache", "GraphiteDawnCache"] {
        let d = base.join(sub);
        if d.is_dir() {
            out.push(d);
        }
    }
    let mut profiles: Vec<PathBuf> = vec![base.to_path_buf()];
    if let Ok(rd) = fs::read_dir(base) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                profiles.push(p);
            }
        }
    }
    for prof in profiles {
        for sub in [
            "Cache",
            "Code Cache",
            "GPUCache",
            "DawnCache",
            "DawnGraphiteCache",
            "DawnWebGPUCache",
            "Service Worker\\CacheStorage",
            "Service Worker\\ScriptCache",
        ] {
            let d = prof.join(sub);
            if d.is_dir() && !out.iter().any(|x| x == &d) {
                out.push(d);
            }
        }
    }
}

fn browser_cache_dirs() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(local) = env_path("LOCALAPPDATA") {
        roots.push(local);
    }
    for profile in user_profile_dirs() {
        roots.push(profile.join("AppData\\Local"));
    }
    let roots = dedupe_paths(roots);
    let mut out = Vec::new();
    for local in roots {
        for rel in [
            "Google\\Chrome\\User Data",
            "Google\\Chrome Beta\\User Data",
            "Google\\Chrome SxS\\User Data",
            "Microsoft\\Edge\\User Data",
            "BraveSoftware\\Brave-Browser\\User Data",
            "Chromium\\User Data",
            "360se6\\User Data",
            "Opera Software\\Opera Stable",
        ] {
            let base = local.join(rel);
            if base.is_dir() {
                collect_chromium_caches(&base, &mut out);
            }
        }
        let ff = local.join("Mozilla\\Firefox\\Profiles");
        if let Ok(rd) = fs::read_dir(&ff) {
            for e in rd.flatten() {
                let p = e.path();
                if !p.is_dir() {
                    continue;
                }
                for sub in ["cache2", "startupCache"] {
                    let d = p.join(sub);
                    if d.is_dir() {
                        out.push(d);
                    }
                }
            }
        }
    }
    dedupe_paths(out)
}

fn kind_targets(kind: JunkKind) -> Targets {
    let root = system_root();
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut files: Vec<PathBuf> = Vec::new();
    match kind {
        JunkKind::Temp => {
            if let Some(t) = env_path("TEMP") {
                dirs.push(t);
            }
            if let Some(t) = env_path("TMP") {
                dirs.push(t);
            }
            for profile in user_profile_dirs() {
                dirs.push(profile.join("AppData\\Local\\Temp"));
            }
            dirs.push(root.join("Temp"));
        }
        JunkKind::BrowserCache => {
            dirs.extend(browser_cache_dirs());
        }
        JunkKind::WinUpdate => {
            dirs.push(root.join("SoftwareDistribution\\Download"));
        }
        JunkKind::Reports => {
            dirs.push(root.join("Minidump"));
            dirs.push(root.join("LiveKernelReports"));
            if let Some(pd) = env_path("ProgramData") {
                dirs.push(pd.join("Microsoft\\Windows\\WER\\ReportArchive"));
                dirs.push(pd.join("Microsoft\\Windows\\WER\\ReportQueue"));
                dirs.push(pd.join("Microsoft\\Windows\\WER\\Temp"));
            }
            for profile in user_profile_dirs() {
                dirs.push(profile.join("AppData\\Local\\CrashDumps"));
                dirs.push(profile.join("AppData\\Local\\Microsoft\\Windows\\WER\\ReportArchive"));
                dirs.push(profile.join("AppData\\Local\\Microsoft\\Windows\\WER\\ReportQueue"));
                dirs.push(profile.join("AppData\\Local\\Microsoft\\Windows\\WER\\Temp"));
            }
            files.push(root.join("MEMORY.DMP"));
        }
        JunkKind::RecycleBin => {}
    }
    Targets {
        dirs: dedupe_paths(dirs),
        files: dedupe_paths(files),
    }
}

fn dir_stats(root: &Path, files: &mut usize, bytes: &mut u64) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let ft = meta.file_type();
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if is_reparse(&meta) {
                    continue;
                }
                stack.push(path);
            } else if ft.is_file() {
                *files += 1;
                *bytes += meta.len();
            }
        }
    }
}

fn recycle_bin_info() -> (u64, usize) {
    unsafe {
        let mut info = win::ShQueryRbInfo {
            cb_size: std::mem::size_of::<win::ShQueryRbInfo>() as u32,
            num_items: 0,
            size_bytes: 0,
        };
        let hr = win::SHQueryRecycleBinW(std::ptr::null(), &mut info);
        if hr == 0 && info.size_bytes > 0 {
            (info.size_bytes as u64, info.num_items.max(0) as usize)
        } else {
            (0, 0)
        }
    }
}

fn scan_kind(kind: JunkKind) -> JunkCategory {
    if kind == JunkKind::RecycleBin {
        let (bytes, files) = recycle_bin_info();
        return JunkCategory {
            kind,
            bytes,
            files,
            locations: vec!["回收站（所有本地磁盘）".to_string()],
        };
    }
    let targets = kind_targets(kind);
    let mut bytes = 0u64;
    let mut files = 0usize;
    let mut locations = Vec::new();
    for dir in &targets.dirs {
        if !dir.is_dir() {
            continue;
        }
        locations.push(dir.to_string_lossy().to_string());
        dir_stats(dir, &mut files, &mut bytes);
    }
    for file in &targets.files {
        if let Ok(meta) = fs::symlink_metadata(file) {
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            locations.push(file.to_string_lossy().to_string());
            files += 1;
            bytes += meta.len();
        }
    }
    JunkCategory {
        kind,
        bytes,
        files,
        locations,
    }
}

pub fn scan(tx: Sender<JunkEvent>) {
    std::thread::spawn(move || {
        let mut handles = Vec::new();
        for kind in ALL_KINDS {
            let tx = tx.clone();
            handles.push(std::thread::spawn(move || {
                let cat = scan_kind(kind);
                let _ = tx.send(JunkEvent::Category(cat));
            }));
        }
        for h in handles {
            let _ = h.join();
        }
        let _ = tx.send(JunkEvent::ScanDone);
    });
}

fn remove_file_force(path: &Path) -> bool {
    if fs::remove_file(path).is_ok() {
        return true;
    }
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            perms.set_readonly(false);
            if fs::set_permissions(path, perms).is_ok() {
                return fs::remove_file(path).is_ok();
            }
        }
    }
    false
}

fn clean_dir_contents(root: &Path, out: &mut CleanStats) {
    let mut stack = vec![root.to_path_buf()];
    let mut files: Vec<(PathBuf, u64)> = Vec::new();
    let mut dirs: Vec<PathBuf> = Vec::new();
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let ft = meta.file_type();
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if is_reparse(&meta) {
                    continue;
                }
                dirs.push(path.clone());
                stack.push(path);
            } else if ft.is_file() {
                files.push((path, meta.len()));
            }
        }
    }
    for (path, len) in files {
        if remove_file_force(&path) {
            out.bytes += len;
            out.removed_files += 1;
        } else {
            out.failed += 1;
        }
    }
    for dir in dirs.into_iter().rev() {
        if fs::remove_dir(&dir).is_ok() {
            out.removed_dirs += 1;
        }
    }
}

fn clean_files(kind: JunkKind, out: &mut CleanStats) {
    let targets = kind_targets(kind);
    for dir in &targets.dirs {
        if !dir.is_dir() {
            continue;
        }
        clean_dir_contents(dir, out);
    }
    for file in &targets.files {
        let Ok(meta) = fs::symlink_metadata(file) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let len = meta.len();
        if remove_file_force(file) {
            out.bytes += len;
            out.removed_files += 1;
        } else {
            out.failed += 1;
        }
    }
}

fn clean_recycle_bin(cat: &JunkCategory, out: &mut CleanStats) {
    const SHERB_NOCONFIRMATION: u32 = 0x1;
    const SHERB_NOPROGRESSUI: u32 = 0x2;
    const SHERB_NOSOUND: u32 = 0x4;
    let hr = unsafe {
        win::SHEmptyRecycleBinW(
            std::ptr::null_mut(),
            std::ptr::null(),
            SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
        )
    };
    if hr == 0 || hr == 1 {
        out.bytes = cat.bytes;
        out.removed_files = cat.files;
    } else if cat.bytes > 0 || cat.files > 0 {
        out.failed += 1;
    }
}

pub fn clean(categories: Vec<JunkCategory>, tx: Sender<JunkEvent>) {
    std::thread::spawn(move || {
        let total = categories.len();
        let mut report = CleanReport::default();
        for (i, cat) in categories.iter().enumerate() {
            let _ = tx.send(JunkEvent::Progress {
                text: format!("正在清理「{}」…", cat.kind.name()),
                done: i,
                total,
            });
            let mut stats = CleanStats::default();
            match cat.kind {
                JunkKind::RecycleBin => clean_recycle_bin(cat, &mut stats),
                _ => clean_files(cat.kind, &mut stats),
            }
            report.bytes += stats.bytes;
            report.removed_files += stats.removed_files;
            report.removed_dirs += stats.removed_dirs;
            report.failed += stats.failed;
        }
        let _ = tx.send(JunkEvent::CleanDone(report));
    });
}
