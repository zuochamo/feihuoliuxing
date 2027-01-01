#![allow(dead_code, non_snake_case)]

use std::ffi::c_void;

pub type Handle = *mut c_void;
pub type Hkey = isize;

pub const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
pub const GENERIC_READ: u32 = 0x8000_0000;
pub const GENERIC_WRITE: u32 = 0x4000_0000;
pub const FILE_SHARE_READ: u32 = 0x1;
pub const FILE_SHARE_WRITE: u32 = 0x2;
pub const OPEN_EXISTING: u32 = 3;
pub const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
pub const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
pub const HKEY_LOCAL_MACHINE: Hkey = 0x8000_0002u32 as i32 as isize;
pub const HKEY_CURRENT_USER: Hkey = 0x8000_0001u32 as i32 as isize;
pub const KEY_READ: u32 = 0x20019;
pub const KEY_WRITE: u32 = 0x20006;
pub const ERROR_NO_MORE_ITEMS: u32 = 259;
pub const INFINITE: u32 = 0xFFFF_FFFF;
pub const TOKEN_QUERY: u32 = 0x0008;
pub const TOKEN_ELEVATION_CLASS: u32 = 20;
pub const SC_MANAGER_ALL_ACCESS: u32 = 0xF003F;
pub const SERVICE_ALL_ACCESS: u32 = 0xF01FF;
pub const SERVICE_KERNEL_DRIVER: u32 = 0x1;
pub const SERVICE_DEMAND_START: u32 = 0x3;
pub const SERVICE_ERROR_NORMAL: u32 = 0x1;
pub const SERVICE_CONTROL_STOP: u32 = 0x1;
pub const ERROR_ALREADY_EXISTS: u32 = 183;
pub const ERROR_SERVICE_EXISTS: u32 = 1073;
pub const ERROR_SERVICE_ALREADY_RUNNING: u32 = 1056;
pub const SW_SHOWNORMAL: i32 = 1;
pub const MEMORYSTATUSEX_LEN: u32 = 64;

#[repr(C)]
#[derive(Clone, Copy, Default)]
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

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FileTime {
    pub low: u32,
    pub high: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MemoryStatusEx {
    pub length: u32,
    pub memory_load: u32,
    pub total_phys: u64,
    pub avail_phys: u64,
    pub total_page_file: u64,
    pub avail_page_file: u64,
    pub total_virtual: u64,
    pub avail_virtual: u64,
    pub avail_extended_virtual: u64,
}

impl Default for MemoryStatusEx {
    fn default() -> Self {
        Self {
            length: MEMORYSTATUSEX_LEN,
            memory_load: 0,
            total_phys: 0,
            avail_phys: 0,
            total_page_file: 0,
            avail_page_file: 0,
            total_virtual: 0,
            avail_virtual: 0,
            avail_extended_virtual: 0,
        }
    }
}

#[link(name = "kernel32")]
extern "system" {
    pub fn GetLastError() -> u32;
    pub fn CloseHandle(h: Handle) -> i32;
    pub fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *mut c_void,
        disposition: u32,
        flags: u32,
        template: Handle,
    ) -> Handle;
    pub fn DeviceIoControl(
        device: Handle,
        code: u32,
        in_buf: *const c_void,
        in_len: u32,
        out_buf: *mut c_void,
        out_len: u32,
        bytes_returned: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
    pub fn GetCurrentThread() -> Handle;
    pub fn SetThreadAffinityMask(thread: Handle, mask: usize) -> usize;
    pub fn Sleep(ms: u32);
    pub fn GlobalMemoryStatusEx(buf: *mut MemoryStatusEx) -> i32;
    pub fn GetModuleFileNameW(module: Handle, buf: *mut u16, size: u32) -> u32;
    pub fn CreateMutexW(attrs: *mut c_void, initial: i32, name: *const u16) -> Handle;
    pub fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
    pub fn ReleaseMutex(h: Handle) -> i32;
    pub fn GetComputerNameW(buf: *mut u16, size: *mut u32) -> i32;
    pub fn GetLocalTime(st: *mut SystemTime);
    pub fn LoadLibraryW(name: *const u16) -> Handle;
    pub fn GetProcAddress(module: Handle, name: *const u8) -> *const c_void;
    pub fn GetCurrentProcess() -> Handle;
    pub fn GetTickCount64() -> u64;
    pub fn FreeLibrary(module: Handle) -> i32;
    pub fn GetSystemTimeAsFileTime(ft: *mut FileTime);
    pub fn GetSystemFirmwareTable(provider: u32, id: u32, buf: *mut c_void, size: u32) -> u32;
    pub fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
}

pub fn sleep_ms(ms: u32) {
    unsafe {
        Sleep(ms);
    }
}

pub fn uptime_secs() -> u64 {
    unsafe { GetTickCount64() / 1000 }
}

#[link(name = "advapi32")]
extern "system" {
    pub fn OpenSCManagerW(machine: *const u16, database: *const u16, access: u32) -> Handle;
    pub fn CreateServiceW(
        scm: Handle,
        name: *const u16,
        display: *const u16,
        access: u32,
        service_type: u32,
        start_type: u32,
        error_control: u32,
        binary_path: *const u16,
        load_order_group: *const u16,
        tag_id: *mut u32,
        dependencies: *const u16,
        service_start_name: *const u16,
        password: *const u16,
    ) -> Handle;
    pub fn OpenServiceW(scm: Handle, name: *const u16, access: u32) -> Handle;
    pub fn StartServiceW(service: Handle, argc: u32, argv: *const *const u16) -> i32;
    pub fn DeleteService(service: Handle) -> i32;
    pub fn ControlService(service: Handle, control: u32, status: *mut c_void) -> i32;
    pub fn CloseServiceHandle(handle: Handle) -> i32;
    pub fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
    pub fn GetTokenInformation(
        token: Handle,
        class: u32,
        info: *mut c_void,
        len: u32,
        ret_len: *mut u32,
    ) -> i32;
    pub fn RegOpenKeyExW(key: Hkey, subkey: *const u16, options: u32, access: u32, out: *mut Hkey) -> i32;
    pub fn RegQueryValueExW(
        key: Hkey,
        value: *const u16,
        reserved: *mut u32,
        ty: *mut u32,
        data: *mut u8,
        size: *mut u32,
    ) -> i32;
    pub fn RegCloseKey(key: Hkey) -> i32;
    pub fn RegEnumKeyExW(
        key: Hkey,
        index: u32,
        name: *mut u16,
        name_len: *mut u32,
        reserved: *mut u32,
        class: *mut u16,
        class_len: *mut u32,
        last_write: *mut FileTime,
    ) -> i32;
    pub fn RegEnumValueW(
        key: Hkey,
        index: u32,
        name: *mut u16,
        name_len: *mut u32,
        reserved: *mut u32,
        ty: *mut u32,
        data: *mut u8,
        data_len: *mut u32,
    ) -> i32;
    pub fn RegDeleteTreeW(key: Hkey, subkey: *const u16) -> i32;
    pub fn RegCreateKeyExW(
        key: Hkey,
        subkey: *const u16,
        reserved: u32,
        class: *const u16,
        options: u32,
        access: u32,
        attrs: *mut c_void,
        out: *mut Hkey,
        disposition: *mut u32,
    ) -> i32;
    pub fn RegSetValueExW(
        key: Hkey,
        value: *const u16,
        reserved: u32,
        ty: u32,
        data: *const u8,
        size: u32,
    ) -> i32;
    pub fn RegDeleteValueW(key: Hkey, value: *const u16) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ShQueryRbInfo {
    pub cb_size: u32,
    pub size_bytes: i64,
    pub num_items: i64,
}

#[link(name = "shell32")]
extern "system" {
    pub fn ShellExecuteW(
        hwnd: *mut c_void,
        op: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
    ) -> isize;
    pub fn SHQueryRecycleBinW(root: *const u16, info: *mut ShQueryRbInfo) -> i32;
    pub fn SHEmptyRecycleBinW(hwnd: *mut c_void, root: *const u16, flags: u32) -> i32;
}

#[link(name = "ntdll")]
extern "system" {
    pub fn NtQuerySystemInformation(class: u32, info: *mut c_void, len: u32, ret_len: *mut u32) -> i32;
    pub fn RtlGetVersion(info: *mut RtlOsVersionInfo) -> i32;
}

#[repr(C)]
pub struct RtlOsVersionInfo {
    pub size: u32,
    pub major: u32,
    pub minor: u32,
    pub build: u32,
    pub platform_id: u32,
    pub csd_version: [u16; 128],
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn is_elevated() -> bool {
    unsafe {
        let mut token: Handle = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elev: u32 = 0;
        let mut len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TOKEN_ELEVATION_CLASS,
            &mut elev as *mut u32 as *mut c_void,
            4,
            &mut len,
        );
        CloseHandle(token);
        ok != 0 && elev != 0
    }
}

pub fn shell_execute(op: &str, file: &str, params: &str, dir: &str, show: i32) -> bool {
    unsafe {
        let r = ShellExecuteW(
            std::ptr::null_mut(),
            wide(op).as_ptr(),
            wide(file).as_ptr(),
            wide(params).as_ptr(),
            wide(dir).as_ptr(),
            show,
        );
        r > 32
    }
}

pub fn open_config_dir(dir: &str) {
    let _ = std::fs::create_dir_all(dir);
    shell_execute("open", dir, "", "", SW_SHOWNORMAL);
}

pub fn current_local_time() -> SystemTime {
    let mut st = SystemTime::default();
    unsafe {
        GetLocalTime(&mut st);
    }
    st
}

pub fn reg_read_string(root: Hkey, subkey: &str, value: &str) -> Option<String> {
    unsafe {
        let mut key: Hkey = 0;
        if RegOpenKeyExW(root, wide(subkey).as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return None;
        }
        let mut ty: u32 = 0;
        let mut size: u32 = 0;
        let name = wide(value);
        let mut rc = RegQueryValueExW(key, name.as_ptr(), std::ptr::null_mut(), &mut ty, std::ptr::null_mut(), &mut size);
        if rc != 0 || size == 0 {
            RegCloseKey(key);
            return None;
        }
        let mut buf = vec![0u8; size as usize + 2];
        rc = RegQueryValueExW(key, name.as_ptr(), std::ptr::null_mut(), &mut ty, buf.as_mut_ptr(), &mut size);
        RegCloseKey(key);
        if rc != 0 {
            return None;
        }
        if ty != 1 && ty != 2 {
            return None;
        }
        let words: Vec<u16> = buf[..size as usize]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&w| w != 0)
            .collect();
        Some(String::from_utf16_lossy(&words).trim().to_string())
    }
}

pub fn reg_read_bytes(root: Hkey, subkey: &str, value: &str) -> Option<(Vec<u8>, u32)> {
    unsafe {
        let mut key: Hkey = 0;
        if RegOpenKeyExW(root, wide(subkey).as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return None;
        }
        let mut ty: u32 = 0;
        let mut size: u32 = 0;
        let name = wide(value);
        let mut rc = RegQueryValueExW(key, name.as_ptr(), std::ptr::null_mut(), &mut ty, std::ptr::null_mut(), &mut size);
        if rc != 0 || size == 0 {
            RegCloseKey(key);
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        rc = RegQueryValueExW(key, name.as_ptr(), std::ptr::null_mut(), &mut ty, buf.as_mut_ptr(), &mut size);
        RegCloseKey(key);
        if rc != 0 {
            return None;
        }
        buf.truncate(size as usize);
        Some((buf, ty))
    }
}

pub fn reg_write_bytes(root: Hkey, subkey: &str, value: &str, data: &[u8]) -> Result<(), u32> {
    unsafe {
        let mut key: Hkey = 0;
        let mut disp: u32 = 0;
        let rc = RegCreateKeyExW(
            root,
            wide(subkey).as_ptr(),
            0,
            std::ptr::null(),
            0,
            KEY_READ | KEY_WRITE,
            std::ptr::null_mut(),
            &mut key,
            &mut disp,
        );
        if rc != 0 {
            return Err(rc as u32);
        }
        let rc = RegSetValueExW(
            key,
            wide(value).as_ptr(),
            0,
            3,
            data.as_ptr(),
            data.len() as u32,
        );
        RegCloseKey(key);
        if rc != 0 {
            Err(rc as u32)
        } else {
            Ok(())
        }
    }
}

pub fn reg_delete_value(root: Hkey, subkey: &str, value: &str) -> Result<(), u32> {
    unsafe {
        let mut key: Hkey = 0;
        let rc = RegOpenKeyExW(root, wide(subkey).as_ptr(), 0, KEY_WRITE, &mut key);
        if rc != 0 {
            return Err(rc as u32);
        }
        let rc = RegDeleteValueW(key, wide(value).as_ptr());
        RegCloseKey(key);
        if rc != 0 {
            Err(rc as u32)
        } else {
            Ok(())
        }
    }
}

pub fn reg_enum_subkeys(root: Hkey, subkey: &str) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let mut key: Hkey = 0;
        if RegOpenKeyExW(root, wide(subkey).as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return out;
        }
        let mut idx = 0u32;
        loop {
            let mut buf = [0u16; 256];
            let mut len = buf.len() as u32;
            let rc = RegEnumKeyExW(
                key,
                idx,
                buf.as_mut_ptr(),
                &mut len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if rc != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
            idx += 1;
        }
        RegCloseKey(key);
    }
    out
}

pub fn computer_name() -> Option<String> {
    unsafe {
        let mut buf = [0u16; 256];
        let mut size = buf.len() as u32;
        if GetComputerNameW(buf.as_mut_ptr(), &mut size) != 0 {
            Some(String::from_utf16_lossy(&buf[..size as usize]))
        } else {
            None
        }
    }
}

pub fn module_path() -> String {
    unsafe {
        let mut buf = [0u16; 1024];
        let n = GetModuleFileNameW(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32);
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

pub fn os_version() -> (u32, u32, u32) {
    let mut info = RtlOsVersionInfo {
        size: std::mem::size_of::<RtlOsVersionInfo>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform_id: 0,
        csd_version: [0; 128],
    };
    unsafe {
        if RtlGetVersion(&mut info) == 0 {
            (info.major, info.minor, info.build)
        } else {
            (10, 0, 0)
        }
    }
}

pub struct NamedMutex {
    handle: Handle,
}

impl NamedMutex {
    pub fn acquire(name: &str) -> Option<Self> {
        unsafe {
            let h = CreateMutexW(std::ptr::null_mut(), 0, wide(name).as_ptr());
            if h.is_null() {
                return None;
            }
            let r = WaitForSingleObject(h, INFINITE);
            if r == 0 || r == 0x80 {
                Some(Self { handle: h })
            } else {
                CloseHandle(h);
                None
            }
        }
    }
}

impl Drop for NamedMutex {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.handle);
            CloseHandle(self.handle);
        }
    }
}

const AUTO_START_TASK: &str = "FeiHuoLiuXing_AutoStart";

fn auto_start_task_file() -> std::path::PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    std::path::PathBuf::from(root)
        .join("System32")
        .join("Tasks")
        .join(AUTO_START_TASK)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn auto_start_enabled() -> bool {
    auto_start_task_file().exists()
}

pub fn set_auto_start(enable: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let task_file = auto_start_task_file();
    if enable {
        let exe = module_path();
        let dir = std::path::Path::new(&exe)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
            (Ok(d), Ok(u)) if !d.trim().is_empty() && !u.trim().is_empty() => {
                format!("{}\\{}", d.trim(), u.trim())
            }
            (_, Ok(u)) if !u.trim().is_empty() => u.trim().to_string(),
            _ => return Err("无法获取当前用户名".to_string()),
        };
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n\
<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\n\
  <RegistrationInfo><Description>飞火流星 开机自动启动</Description></RegistrationInfo>\n\
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId><Delay>PT3S</Delay></LogonTrigger></Triggers>\n\
  <Principals><Principal id=\"Author\"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>\n\
  <Settings>\n\
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\n\
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\n\
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\n\
    <AllowHardTerminate>true</AllowHardTerminate>\n\
    <StartWhenAvailable>false</StartWhenAvailable>\n\
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>\n\
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>\n\
    <AllowStartOnDemand>true</AllowStartOnDemand>\n\
    <Enabled>true</Enabled><Hidden>false</Hidden><RunOnlyIfIdle>false</RunOnlyIfIdle><WakeToRun>false</WakeToRun>\n\
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>7</Priority>\n\
  </Settings>\n\
  <Actions Context=\"Author\"><Exec><Command>{exe}</Command><WorkingDirectory>{dir}</WorkingDirectory></Exec></Actions>\n\
</Task>\n",
            user = xml_escape(&user),
            exe = xml_escape(&exe),
            dir = xml_escape(&dir),
        );
        let mut bytes = vec![0xFFu8, 0xFEu8];
        for u in xml.encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        let tmp = std::env::temp_dir().join("fhlx_autostart_task.xml");
        std::fs::write(&tmp, bytes).map_err(|e| format!("写入计划任务配置失败：{}", e))?;
        let result = std::process::Command::new("schtasks.exe")
            .arg("/Create")
            .arg("/TN")
            .arg(AUTO_START_TASK)
            .arg("/XML")
            .arg(&tmp)
            .arg("/F")
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let _ = std::fs::remove_file(&tmp);
        let output = result.map_err(|e| format!("无法调用计划任务工具：{}", e))?;
        if !output.status.success() {
            return Err(format!(
                "开启开机自启失败（退出码 {}），请确认程序以管理员身份运行",
                output.status.code().unwrap_or(-1)
            ));
        }
        if !task_file.exists() {
            return Err("计划任务创建后未找到任务文件".to_string());
        }
        Ok(())
    } else {
        if !task_file.exists() {
            return Ok(());
        }
        let output = std::process::Command::new("schtasks.exe")
            .arg("/Delete")
            .arg("/TN")
            .arg(AUTO_START_TASK)
            .arg("/F")
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("无法调用计划任务工具：{}", e))?;
        if !output.status.success() && task_file.exists() {
            return Err(format!(
                "关闭开机自启失败（退出码 {}）",
                output.status.code().unwrap_or(-1)
            ));
        }
        Ok(())
    }
}

pub fn wide_lower(s: &str) -> String {
    s.to_lowercase()
}

pub fn utf16_trim(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}
