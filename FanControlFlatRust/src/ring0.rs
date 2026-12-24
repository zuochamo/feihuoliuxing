#![allow(dead_code)]

use crate::win::*;
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

static DRIVER_BYTES: &[u8] = include_bytes!("../resources/WinRing0x64.sys");

const DEVICE_NAME: &str = "\\\\.\\WinRing0_1_2_0";

const IOCTL_GET_REFCOUNT: u32 = 0x9C40_2004;
const IOCTL_READ_MSR: u32 = 0x9C40_2084;
const IOCTL_WRITE_MSR: u32 = 0x9C40_2088;
const IOCTL_READ_IO_PORT_BYTE: u32 = 0x9C40_60CC;
const IOCTL_WRITE_IO_PORT_BYTE: u32 = 0x9C40_A0D8;
const IOCTL_READ_PCI_CONFIG: u32 = 0x9C40_6144;
const IOCTL_WRITE_PCI_CONFIG: u32 = 0x9C40_A148;

pub struct Ring0 {
    device: Handle,
    scm: Handle,
    service: Handle,
    service_name: Vec<u16>,
    loaded: bool,
}

impl Ring0 {
    pub fn open() -> Result<Self, String> {
        let exe = module_path();
        let service = "R0FeiHuoLiuXing".to_string();
        let service_name = wide(&service);

        // Extract driver next to the executable (fallback to temp dir).
        let exe_dir = Path::new(&exe).parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let mut driver_path = exe_dir.join(format!("{}.sys", service));
        if std::fs::write(&driver_path, DRIVER_BYTES).is_err() {
            let tmp = std::env::temp_dir().join(format!("{}.sys", service));
            std::fs::write(&tmp, DRIVER_BYTES).map_err(|e| format!("写入驱动失败: {}", e))?;
            driver_path = tmp;
        }
        let driver_wide: Vec<u16> = driver_path.as_os_str().encode_wide().chain(Some(0)).collect();

        unsafe {
            let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_ALL_ACCESS);
            if scm.is_null() {
                return Err(format!("无法打开服务管理器（错误 {}）", GetLastError()));
            }

            let mut svc = CreateServiceW(
                scm,
                service_name.as_ptr(),
                service_name.as_ptr(),
                SERVICE_ALL_ACCESS,
                SERVICE_KERNEL_DRIVER,
                SERVICE_DEMAND_START,
                SERVICE_ERROR_NORMAL,
                driver_wide.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            );
            if svc.is_null() {
                let err = GetLastError();
                if err == ERROR_SERVICE_EXISTS || err == 1072 {
                    // Stale service from a crashed instance: remove and recreate.
                    let old = OpenServiceW(scm, service_name.as_ptr(), SERVICE_ALL_ACCESS);
                    if !old.is_null() {
                        let mut status = [0u8; 64];
                        ControlService(old, SERVICE_CONTROL_STOP, status.as_mut_ptr() as *mut c_void);
                        DeleteService(old);
                        CloseServiceHandle(old);
                    }
                    Sleep(300);
                    svc = CreateServiceW(
                        scm,
                        service_name.as_ptr(),
                        service_name.as_ptr(),
                        SERVICE_ALL_ACCESS,
                        SERVICE_KERNEL_DRIVER,
                        SERVICE_DEMAND_START,
                        SERVICE_ERROR_NORMAL,
                        driver_wide.as_ptr(),
                        std::ptr::null(),
                        std::ptr::null_mut(),
                        std::ptr::null(),
                        std::ptr::null(),
                        std::ptr::null(),
                    );
                }
            }
            if svc.is_null() {
                let e = GetLastError();
                CloseServiceHandle(scm);
                return Err(format!("创建内核服务失败（错误 {}）", e));
            }

            let started = StartServiceW(svc, 0, std::ptr::null());
            if started == 0 {
                let e = GetLastError();
                if e != ERROR_SERVICE_ALREADY_RUNNING && e != 1058 {
                    // 1058 = service disabled / marked for deletion
                    DeleteService(svc);
                    CloseServiceHandle(svc);
                    CloseServiceHandle(scm);
                    return Err(format!("启动内核驱动失败（错误 {}）", e));
                }
            }

            let device = CreateFileW(
                wide(DEVICE_NAME).as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            );
            if device == INVALID_HANDLE_VALUE {
                let e = GetLastError();
                DeleteService(svc);
                CloseServiceHandle(svc);
                CloseServiceHandle(scm);
                return Err(format!("打开驱动设备失败（错误 {}）", e));
            }

            Ok(Self {
                device,
                scm,
                service: svc,
                service_name,
                loaded: true,
            })
        }
    }

    fn ioctl(&self, code: u32, input: &[u8], output: &mut [u8]) -> bool {
        let mut returned: u32 = 0;
        unsafe {
            DeviceIoControl(
                self.device,
                code,
                input.as_ptr() as *const c_void,
                input.len() as u32,
                output.as_mut_ptr() as *mut c_void,
                output.len() as u32,
                &mut returned,
                std::ptr::null_mut(),
            ) != 0
        }
    }

    pub fn read_msr(&self, index: u32) -> Option<u64> {
        let mut out = [0u8; 8];
        if self.ioctl(IOCTL_READ_MSR, &index.to_le_bytes(), &mut out) {
            Some(u64::from_le_bytes(out))
        } else {
            None
        }
    }

    pub fn write_msr(&self, index: u32, value: u64) -> bool {
        let mut input = [0u8; 12];
        input[..4].copy_from_slice(&index.to_le_bytes());
        input[4..].copy_from_slice(&value.to_le_bytes());
        self.ioctl(IOCTL_WRITE_MSR, &input, &mut [])
    }

    pub fn io_read(&self, port: u16) -> u8 {
        let mut out = [0u8; 4];
        if self.ioctl(IOCTL_READ_IO_PORT_BYTE, &(port as u32).to_le_bytes(), &mut out) {
            out[0]
        } else {
            0xFF
        }
    }

    pub fn io_write(&self, port: u16, value: u8) {
        let mut input = [0u8; 5];
        input[..4].copy_from_slice(&(port as u32).to_le_bytes());
        input[4] = value;
        self.ioctl(IOCTL_WRITE_IO_PORT_BYTE, &input, &mut []);
    }

    pub fn pci_read(&self, pci_addr: u32, reg: u8) -> Option<u32> {
        let mut input = [0u8; 8];
        input[..4].copy_from_slice(&pci_addr.to_le_bytes());
        input[4..].copy_from_slice(&(reg as u32).to_le_bytes());
        let mut out = [0u8; 4];
        if self.ioctl(IOCTL_READ_PCI_CONFIG, &input, &mut out) {
            Some(u32::from_le_bytes(out))
        } else {
            None
        }
    }

    pub fn pci_write(&self, pci_addr: u32, reg: u8, value: u32) -> bool {
        let mut input = [0u8; 12];
        input[..4].copy_from_slice(&pci_addr.to_le_bytes());
        input[4..8].copy_from_slice(&(reg as u32).to_le_bytes());
        input[8..].copy_from_slice(&value.to_le_bytes());
        self.ioctl(IOCTL_WRITE_PCI_CONFIG, &input, &mut [])
    }
}

impl Drop for Ring0 {
    fn drop(&mut self) {
        if !self.loaded {
            return;
        }
        unsafe {
            let mut out = [0u8; 4];
            let mut returned = 0u32;
            DeviceIoControl(
                self.device,
                IOCTL_GET_REFCOUNT,
                std::ptr::null(),
                0,
                out.as_mut_ptr() as *mut c_void,
                4,
                &mut returned,
                std::ptr::null_mut(),
            );
            let refcount = u32::from_le_bytes(out);
            CloseHandle(self.device);
            if refcount <= 1 {
                let mut status = [0u8; 64];
                ControlService(self.service, SERVICE_CONTROL_STOP, status.as_mut_ptr() as *mut c_void);
                DeleteService(self.service);
            }
            CloseServiceHandle(self.service);
            CloseServiceHandle(self.scm);
        }
    }
}

