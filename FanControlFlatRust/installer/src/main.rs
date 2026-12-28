#![windows_subsystem = "windows"]

use std::ffi::c_void;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::null_mut;
use std::time::Duration;

const APP_VERSION: &str = env!("FHLX_APP_VERSION");
const PRODUCT_NAME: &str = "飞火流星";
const APP_EXE_NAME: &str = "飞火流星.exe";
const UNINSTALLER_NAME: &str = "卸载飞火流星.exe";
const REG_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\FeiHuoLiuXing";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
const PROCESS_TERMINATE: u32 = 0x0001;
const SYNCHRONIZE: u32 = 0x0010_0000;
const PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.exe"));

#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

type Handle = *mut c_void;
type Hkey = isize;

const HKEY_LOCAL_MACHINE: Hkey = 0x8000_0002u32 as i32 as isize;
const CSIDL_PROGRAMS: i32 = 0x0002;
const CSIDL_DESKTOPDIRECTORY: i32 = 0x0010;
const MB_OK: u32 = 0x0;
const MB_YESNO: u32 = 0x4;
const MB_ICONERROR: u32 = 0x10;
const MB_ICONINFORMATION: u32 = 0x40;
const MB_ICONQUESTION: u32 = 0x20;
const IDYES: i32 = 6;

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> Handle;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
    fn CloseHandle(h: Handle) -> i32;
    fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    fn Sleep(ms: u32);
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
    fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
    fn TerminateProcess(h: Handle, code: u32) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        hwnd: *mut c_void,
        op: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
    ) -> isize;
    fn SHGetFolderPathW(
        hwnd: *mut c_void,
        csidl: i32,
        token: Handle,
        flags: u32,
        path: *mut u16,
    ) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(hwnd: *mut c_void, text: *const u16, caption: *const u16, flags: u32) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegCreateKeyExW(
        hkey: Hkey,
        subkey: *const u16,
        reserved: u32,
        class: *mut u16,
        options: u32,
        sam: u32,
        security: *mut c_void,
        result: *mut Hkey,
        disposition: *mut u32,
    ) -> i32;
    fn RegSetValueExW(
        hkey: Hkey,
        name: *const u16,
        reserved: u32,
        ty: u32,
        data: *const u8,
        len: u32,
    ) -> i32;
    fn RegDeleteTreeW(hkey: Hkey, subkey: *const u16) -> i32;
    fn RegCloseKey(hkey: Hkey) -> i32;
    fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
    fn GetTokenInformation(
        token: Handle,
        class: u32,
        info: *mut c_void,
        len: u32,
        ret_len: *mut u32,
    ) -> i32;
}

#[derive(Default, Clone)]
struct Options {
    silent: bool,
    update: bool,
    uninstall: bool,
    launch: bool,
    version: bool,
    help: bool,
    dir: Option<PathBuf>,
    pid: Option<u32>,
    extract: Option<PathBuf>,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn msg(text: &str, caption: &str, flags: u32) -> i32 {
    let t = wide(text);
    let c = wide(caption);
    unsafe { MessageBoxW(null_mut(), t.as_ptr(), c.as_ptr(), flags) }
}

fn parse_args() -> Options {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut o = Options::default();
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--silent" | "/S" | "/s" => o.silent = true,
            "--update" => o.update = true,
            "--uninstall" | "/uninstall" => o.uninstall = true,
            "--launch" => o.launch = true,
            "--version" | "-V" => o.version = true,
            "--help" | "/?" => o.help = true,
            "--dir" | "/DIR" => {
                i += 1;
                if i < args.len() {
                    o.dir = Some(PathBuf::from(&args[i]));
                }
            }
            "--pid" => {
                i += 1;
                if i < args.len() {
                    o.pid = args[i].parse().ok();
                }
            }
            "--extract" => {
                i += 1;
                if i < args.len() {
                    o.extract = Some(PathBuf::from(&args[i]));
                }
            }
            _ => {
                if let Some(v) = a.strip_prefix("--dir=").or_else(|| a.strip_prefix("/DIR=")) {
                    o.dir = Some(PathBuf::from(v));
                } else if let Some(v) = a.strip_prefix("--pid=") {
                    o.pid = v.parse().ok();
                } else if let Some(v) = a.strip_prefix("--extract=") {
                    o.extract = Some(PathBuf::from(v));
                }
            }
        }
        i += 1;
    }
    o
}

fn is_elevated() -> bool {
    unsafe {
        let mut token: Handle = null_mut();
        if OpenProcessToken(GetCurrentProcess(), 0x0008, &mut token) == 0 {
            return false;
        }
        let mut elevated: u32 = 0;
        let mut len: u32 = 0;
        let ok = GetTokenInformation(token, 20, &mut elevated as *mut u32 as *mut c_void, 4, &mut len);
        CloseHandle(token);
        ok != 0 && elevated != 0
    }
}

fn quote_arg(s: &str) -> String {
    if s.is_empty() {
        return "\"\"".to_string();
    }
    if s.contains([' ', '\t', '"']) {
        format!("\"{}\"", s.replace('"', "\\\""))
    } else {
        s.to_string()
    }
}

fn elevate_self() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let params = args.iter().map(|a| quote_arg(a)).collect::<Vec<_>>().join(" ");
    let exe_w = wide(&exe.to_string_lossy());
    let op_w = wide("runas");
    let params_w = wide(&params);
    let r = unsafe {
        ShellExecuteW(
            null_mut(),
            op_w.as_ptr(),
            exe_w.as_ptr(),
            params_w.as_ptr(),
            null_mut(),
            1,
        )
    };
    r as isize > 32
}

fn default_install_dir() -> PathBuf {
    let pf = std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Program Files"));
    pf.join(PRODUCT_NAME)
}

fn wait_pid(pid: Option<u32>) {
    let Some(pid) = pid else {
        return;
    };
    unsafe {
        let h = OpenProcess(SYNCHRONIZE, 0, pid);
        if !h.is_null() {
            WaitForSingleObject(h, 15000);
            CloseHandle(h);
        }
        Sleep(300);
    }
}

fn find_processes_by_name(name: &str) -> Vec<u32> {
    let mut out = Vec::new();
    let target = name.to_lowercase();
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap.is_null() || snap as isize == -1 {
        return out;
    }
    let mut entry: ProcessEntry32W = unsafe { std::mem::zeroed() };
    entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
    let mut ok = unsafe { Process32FirstW(snap, &mut entry) };
    while ok != 0 {
        let end = entry
            .sz_exe_file
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.sz_exe_file.len());
        let exe = String::from_utf16_lossy(&entry.sz_exe_file[..end]);
        if exe.to_lowercase() == target {
            out.push(entry.th32_process_id);
        }
        ok = unsafe { Process32NextW(snap, &mut entry) };
    }
    unsafe {
        CloseHandle(snap);
    }
    out
}

fn terminate_pid(pid: u32) -> bool {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE | SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return false;
        }
        let ok = TerminateProcess(h, 1) != 0;
        if ok {
            WaitForSingleObject(h, 3000);
        }
        CloseHandle(h);
        ok
    }
}

/// 关闭仍在运行的旧版主程序，避免安装包覆盖文件时被占用导致安装失败。
fn close_old_processes(opts: &Options) -> Result<(), String> {
    wait_pid(opts.pid);
    let me = std::process::id();
    let pids: Vec<u32> = find_processes_by_name(APP_EXE_NAME)
        .into_iter()
        .filter(|&p| p != me)
        .collect();
    if pids.is_empty() {
        return Ok(());
    }
    for &pid in &pids {
        let _ = terminate_pid(pid);
    }
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(200));
        let alive: Vec<u32> = find_processes_by_name(APP_EXE_NAME)
            .into_iter()
            .filter(|&p| p != me)
            .collect();
        if alive.is_empty() {
            std::thread::sleep(Duration::from_millis(200));
            return Ok(());
        }
    }
    Err(format!(
        "检测到飞火流星仍在运行（PID：{}），无法自动关闭。请手动退出飞火流星后重试。",
        pids.iter()
            .map(|p| p.to_string())
            .collect::<Vec<_>>()
            .join("、")
    ))
}

fn replace_file(src: &Path, dst: &Path) -> Result<(), std::io::Error> {
    let from = wide(&src.to_string_lossy());
    let to = wide(&dst.to_string_lossy());
    let ok = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0x1 | 0x8) };
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn write_exe_with_retry(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let target = dir.join(name);
    let tmp = dir.join(format!("{}.new", name));
    fs::write(&tmp, bytes).map_err(|e| format!("无法写入临时文件 {}：{}", tmp.display(), e))?;
    let mut last_err = None;
    for _ in 0..20 {
        match replace_file(&tmp, &target) {
            Ok(()) => return Ok(target),
            Err(e) => {
                last_err = Some(e);
                std::thread::sleep(Duration::from_millis(300));
            }
        }
    }
    let _ = fs::remove_file(&tmp);
    Err(format!(
        "无法写入 {}：{}（请先退出正在运行的飞火流星）",
        target.display(),
        last_err
            .map(|e| e.to_string())
            .unwrap_or_else(|| "未知错误".to_string())
    ))
}

fn copy_uninstaller(dir: &Path) -> Result<(), String> {
    let cur = std::env::current_exe().map_err(|e| format!("无法定位安装程序：{}", e))?;
    let dst = dir.join(UNINSTALLER_NAME);
    if cur == dst {
        return Ok(());
    }
    let bytes = fs::read(&cur).map_err(|e| format!("无法读取安装程序自身：{}", e))?;
    let target = dir.join(UNINSTALLER_NAME);
    let tmp = dir.join(format!("{}.new", UNINSTALLER_NAME));
    fs::write(&tmp, bytes).map_err(|e| format!("无法写入卸载程序：{}", e))?;
    match replace_file(&tmp, &target) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(format!("无法写入卸载程序 {}：{}", target.display(), e))
        }
    }
}

fn reg_set_string(key: Hkey, name: &str, value: &str) -> Result<(), String> {
    let name_w = wide(name);
    let data_w = wide(value);
    let bytes =
        unsafe { std::slice::from_raw_parts(data_w.as_ptr() as *const u8, data_w.len() * 2) };
    let rc = unsafe { RegSetValueExW(key, name_w.as_ptr(), 0, 1, bytes.as_ptr(), bytes.len() as u32) };
    if rc != 0 {
        Err(format!("写入注册表项 {} 失败（错误 {}）", name, rc))
    } else {
        Ok(())
    }
}

fn reg_set_dword(key: Hkey, name: &str, value: u32) -> Result<(), String> {
    let name_w = wide(name);
    let data = value.to_le_bytes();
    let rc = unsafe { RegSetValueExW(key, name_w.as_ptr(), 0, 4, data.as_ptr(), data.len() as u32) };
    if rc != 0 {
        Err(format!("写入注册表项 {} 失败（错误 {}）", name, rc))
    } else {
        Ok(())
    }
}

fn register_uninstall(dir: &Path, exe: &Path, uninstaller: &Path) -> Result<(), String> {
    let subkey = wide(REG_KEY);
    let mut key: Hkey = 0;
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            0,
            null_mut(),
            0,
            0xF003F,
            null_mut(),
            &mut key,
            null_mut(),
        )
    };
    if rc != 0 {
        return Err(format!("无法创建卸载注册表项（错误 {}）", rc));
    }
    let r = (|| -> Result<(), String> {
        reg_set_string(key, "DisplayName", PRODUCT_NAME)?;
        reg_set_string(key, "DisplayVersion", APP_VERSION)?;
        reg_set_string(key, "Publisher", "FeiHuoLiuXing")?;
        reg_set_string(key, "InstallLocation", &dir.to_string_lossy())?;
        reg_set_string(key, "DisplayIcon", &format!("{},0", exe.display()))?;
        reg_set_string(
            key,
            "UninstallString",
            &format!("\"{}\" --uninstall", uninstaller.display()),
        )?;
        reg_set_string(
            key,
            "QuietUninstallString",
            &format!("\"{}\" --uninstall --silent", uninstaller.display()),
        )?;
        reg_set_dword(key, "NoModify", 1)?;
        reg_set_dword(key, "NoRepair", 1)?;
        Ok(())
    })();
    unsafe {
        RegCloseKey(key);
    }
    r
}

fn folder_from_csidl(csidl: i32) -> Option<PathBuf> {
    let mut buf = [0u16; 260];
    let hr = unsafe { SHGetFolderPathW(null_mut(), csidl, null_mut(), 0, buf.as_mut_ptr()) };
    if hr != 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..end])))
}

fn ps_escape(s: &str) -> String {
    s.replace('\'', "''")
}

fn create_shortcut(link: &Path, target: &Path, working_dir: &Path) -> bool {
    let link_s = ps_escape(&link.to_string_lossy());
    let target_s = ps_escape(&target.to_string_lossy());
    let dir_s = ps_escape(&working_dir.to_string_lossy());
    let icon_s = ps_escape(&format!("{},0", target.display()));
    let script = format!(
        "$w=New-Object -ComObject WScript.Shell; $s=$w.CreateShortcut('{}'); $s.TargetPath='{}'; $s.WorkingDirectory='{}'; $s.IconLocation='{}'; $s.Save()",
        link_s, target_s, dir_s, icon_s
    );
    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn create_shortcuts(dir: &Path, exe: &Path) -> Vec<String> {
    let mut warnings = Vec::new();
    if let Some(programs) = folder_from_csidl(CSIDL_PROGRAMS) {
        if !create_shortcut(&programs.join(format!("{}.lnk", PRODUCT_NAME)), exe, dir) {
            warnings.push("创建开始菜单快捷方式失败".to_string());
        }
    }
    if let Some(desktop) = folder_from_csidl(CSIDL_DESKTOPDIRECTORY) {
        if !create_shortcut(&desktop.join(format!("{}.lnk", PRODUCT_NAME)), exe, dir) {
            warnings.push("创建桌面快捷方式失败".to_string());
        }
    }
    warnings
}

fn remove_shortcuts() {
    if let Some(programs) = folder_from_csidl(CSIDL_PROGRAMS) {
        let _ = fs::remove_file(programs.join(format!("{}.lnk", PRODUCT_NAME)));
    }
    if let Some(desktop) = folder_from_csidl(CSIDL_DESKTOPDIRECTORY) {
        let _ = fs::remove_file(desktop.join(format!("{}.lnk", PRODUCT_NAME)));
    }
}

fn install_app(opts: &Options, dir: &Path) -> Result<Vec<String>, String> {
    fs::create_dir_all(dir).map_err(|e| format!("无法创建安装目录 {}：{}", dir.display(), e))?;
    close_old_processes(opts)?;
    let exe = write_exe_with_retry(dir, APP_EXE_NAME, PAYLOAD)?;
    let mut warnings = Vec::new();
    if let Err(e) = copy_uninstaller(dir) {
        warnings.push(e);
    }
    if let Err(e) = register_uninstall(dir, &exe, &dir.join(UNINSTALLER_NAME)) {
        warnings.push(e);
    }
    if !opts.update {
        warnings.extend(create_shortcuts(dir, &exe));
    }
    Ok(warnings)
}

fn schedule_self_delete(self_path: &Path, dir: &Path) {
    let cmd = format!(
        "ping 127.0.0.1 -n 3 >NUL & del /F /Q \"{}\" & rmdir \"{}\" 2>NUL",
        self_path.display(),
        dir.display()
    );
    let _ = Command::new("cmd.exe")
        .arg("/C")
        .raw_arg(format!("\"{}\"", cmd))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

fn uninstall_app(opts: &Options) -> Result<(), String> {
    let dir = opts.dir.clone().unwrap_or_else(default_install_dir);
    if !opts.silent {
        let text = format!(
            "确定要卸载 {} v{} 吗？\n\n安装目录：{}",
            PRODUCT_NAME,
            APP_VERSION,
            dir.display()
        );
        if msg(&text, PRODUCT_NAME, MB_YESNO | MB_ICONQUESTION) != IDYES {
            return Ok(());
        }
    }
    wait_pid(opts.pid);
    let me = std::process::id();
    for pid in find_processes_by_name(APP_EXE_NAME) {
        if pid != me {
            let _ = terminate_pid(pid);
        }
    }
    std::thread::sleep(Duration::from_millis(400));
    remove_shortcuts();
    let subkey = wide(REG_KEY);
    unsafe {
        RegDeleteTreeW(HKEY_LOCAL_MACHINE, subkey.as_ptr());
    }
    let exe = dir.join(APP_EXE_NAME);
    for _ in 0..10 {
        if fs::remove_file(&exe).is_ok() || !exe.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let _ = fs::remove_file(dir.join("R0FeiHuoLiuXing.sys"));
    let _ = fs::remove_file(dir.join("FeiHuoLiuXing.sys"));
    let uninstaller = dir.join(UNINSTALLER_NAME);
    let current = std::env::current_exe().ok();
    let self_is_uninstaller = current.as_ref().map(|p| p == &uninstaller).unwrap_or(false);
    if self_is_uninstaller {
        schedule_self_delete(&uninstaller, &dir);
    } else {
        let _ = fs::remove_file(&uninstaller);
        let _ = fs::remove_dir(&dir);
    }
    Ok(())
}

fn launch_app(dir: &Path) {
    let exe = dir.join(APP_EXE_NAME);
    if exe.is_file() {
        let _ = Command::new(&exe).current_dir(dir).spawn();
    }
}

fn extract_payload(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("无法创建目录：{}", e))?;
    fs::write(dir.join(APP_EXE_NAME), PAYLOAD).map_err(|e| format!("写入文件失败：{}", e))?;
    Ok(())
}

fn run() -> Result<(), String> {
    let mut opts = parse_args();
    if opts.version {
        println!("{}", APP_VERSION);
        return Ok(());
    }
    if let Some(dir) = opts.extract.clone() {
        return extract_payload(&dir);
    }
    if opts.help {
        let text = format!(
            "飞火流星 安装程序 v{}\n\n\
             --silent          静默安装 / 卸载\n\
             --update          以更新模式覆盖安装（配合 --dir 使用）\n\
             --dir <目录>      指定安装目录\n\
             --pid <PID>       等待指定进程退出后再覆盖文件\n\
             --uninstall       卸载\n\
             --launch          安装完成后启动程序\n\
             --extract <目录>  仅释放内嵌的主程序（用于校验）",
            APP_VERSION
        );
        msg(&text, PRODUCT_NAME, MB_OK | MB_ICONINFORMATION);
        return Ok(());
    }
    if !is_elevated() {
        if elevate_self() {
            return Ok(());
        }
        if !opts.silent {
            msg("需要管理员权限才能安装或卸载飞火流星。", PRODUCT_NAME, MB_OK | MB_ICONERROR);
        }
        return Err("需要管理员权限".to_string());
    }
    if opts.uninstall {
        if opts.dir.is_none() {
            if let Ok(cur) = std::env::current_exe() {
                if let Some(parent) = cur.parent() {
                    opts.dir = Some(parent.to_path_buf());
                }
            }
        }
        uninstall_app(&opts)?;
        if !opts.silent {
            msg(
                &format!("{} 已卸载。", PRODUCT_NAME),
                PRODUCT_NAME,
                MB_OK | MB_ICONINFORMATION,
            );
        }
        return Ok(());
    }

    let dir = opts.dir.clone().unwrap_or_else(default_install_dir);
    if !opts.silent {
        let running = find_processes_by_name(APP_EXE_NAME)
            .into_iter()
            .any(|p| p != std::process::id());
        let running_note = if running {
            "\n\n检测到飞火流星正在运行，继续后将自动关闭旧版进程再安装。"
        } else {
            ""
        };
        let text = if opts.update {
            format!(
                "即将更新 {} 到 v{}\n\n安装目录：{}{}",
                PRODUCT_NAME,
                APP_VERSION,
                dir.display(),
                running_note
            )
        } else {
            format!(
                "即将安装 {} v{}\n\n安装目录：{}{}",
                PRODUCT_NAME,
                APP_VERSION,
                dir.display(),
                running_note
            )
        };
        if msg(&text, PRODUCT_NAME, MB_YESNO | MB_ICONQUESTION) != IDYES {
            return Ok(());
        }
    }
    let warnings = install_app(&opts, &dir)?;
    if !opts.silent {
        let mut text = format!("{} v{} 安装完成！", PRODUCT_NAME, APP_VERSION);
        if !warnings.is_empty() {
            text.push_str("\n\n注意事项：\n");
            for w in &warnings {
                text.push_str(&format!("- {}\n", w));
            }
        }
        msg(&text, PRODUCT_NAME, MB_OK | MB_ICONINFORMATION);
    }
    if opts.launch || !opts.silent {
        launch_app(&dir);
    }
    Ok(())
}

fn main() {
    let silent = std::env::args().any(|a| matches!(a.as_str(), "--silent" | "/S" | "/s"));
    let update_mode = std::env::args().any(|a| a == "--update");
    if let Err(e) = run() {
        if !silent || update_mode {
            msg(&format!("操作失败：\n{}", e), PRODUCT_NAME, MB_OK | MB_ICONERROR);
        }
        std::process::exit(1);
    }
}
