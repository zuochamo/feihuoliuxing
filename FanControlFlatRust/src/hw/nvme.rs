use crate::hw::{SensorDump, SType};
use crate::model::{fmt_0_1, fmt_0_2, Reading};
use crate::win::*;
use std::ffi::c_void;

pub const HW_GROUP: &str = "存储";
pub const HW_TYPE: &str = "存储设备";

const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
const IOCTL_DISK_PERFORMANCE: u32 = 0x0007_0020;
const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;

const BUS_TYPE_NVME: u32 = 17;

pub struct Nvme {
    pub index: u32,
    handle: Handle,
    pub model: String,
    drives: Vec<String>,
    last_read: (u64, u64),
    last_write: (u64, u64),
    last_total: (u64, u64),
    read_activity: f64,
    write_activity: f64,
    total_activity: f64,
    perf_started: bool,
    health_ok: bool,
    last_health: Option<HealthInfo>,
}

#[derive(Clone)]
struct HealthInfo {
    composite_temp: Option<f32>,
    available_spare: f32,
    available_spare_threshold: f32,
    percentage_used: f32,
    data_read: f32,
    data_written: f32,
    temp_sensors: Vec<(usize, f32)>,
}

impl Nvme {
    pub fn enumerate() -> Vec<Nvme> {
        let mut result = Vec::new();
        for i in 0..16u32 {
            let path = format!("\\\\.\\PhysicalDrive{}", i);
            let handle = unsafe {
                let mut h = CreateFileW(
                    wide(&path).as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null_mut(),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    std::ptr::null_mut(),
                );
                if h == INVALID_HANDLE_VALUE {
                    h = CreateFileW(
                        wide(&path).as_ptr(),
                        GENERIC_READ,
                        FILE_SHARE_READ | FILE_SHARE_WRITE,
                        std::ptr::null_mut(),
                        OPEN_EXISTING,
                        FILE_ATTRIBUTE_NORMAL,
                        std::ptr::null_mut(),
                    );
                }
                h
            };
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                continue;
            }

            let bus_type = query_bus_type(handle).unwrap_or(0);
            if bus_type != BUS_TYPE_NVME {
                unsafe { CloseHandle(handle) };
                continue;
            }

            let Some(model) = nvme_identify_model(handle) else {
                unsafe { CloseHandle(handle) };
                continue;
            };
            let drives = find_logical_drives(i);
            let nvme = Nvme {
                index: i,
                handle,
                model,
                drives,
                last_read: (0, 0),
                last_write: (0, 0),
                last_total: (0, 0),
                read_activity: 0.0,
                write_activity: 0.0,
                total_activity: 0.0,
                perf_started: false,
                health_ok: false,
                last_health: None,
            };
            // Probe health log once so a non-responsive device is skipped.
            if nvme_fetch_health(handle).is_some() {
                result.push(nvme);
            } else {
                unsafe { CloseHandle(handle) };
            }
        }
        result
    }

    pub fn hw_id(&self) -> String {
        format!("/nvme/{}", self.index)
    }

    pub fn update(&mut self) -> (Vec<Reading>, Vec<SensorDump>) {
        let mut temps = Vec::new();
        let mut sensors = Vec::new();

        let health = nvme_fetch_health(self.handle);
        self.health_ok = health.is_some();
        if let Some(h) = &health {
            self.last_health = Some(h.clone());
        }
        let hw_id = self.hw_id();

        if let Some(h) = &self.last_health {
            // Temperature (index 0)
            if let Some(t) = h.composite_temp {
                temps.push(Reading {
                    id: format!("{}/temperature/0", hw_id),
                    name: "Temperature".to_string(),
                    hardware_name: self.model.clone(),
                    group: HW_GROUP.to_string(),
                    value: Some(t),
                });
                sensors.push(SensorDump {
                    stype: SType::Temperature,
                    name: "Temperature".to_string(),
                    display: format!("{} °C", fmt_0_1(t)),
                });
            }
            sensors.push(SensorDump {
                stype: SType::Level,
                name: "Available Spare".to_string(),
                display: fmt_0_2(h.available_spare),
            });
            sensors.push(SensorDump {
                stype: SType::Level,
                name: "Available Spare Threshold".to_string(),
                display: fmt_0_2(h.available_spare_threshold),
            });
            sensors.push(SensorDump {
                stype: SType::Level,
                name: "Percentage Used".to_string(),
                display: fmt_0_2(h.percentage_used),
            });
            sensors.push(SensorDump {
                stype: SType::Data,
                name: "Data Read".to_string(),
                display: fmt_0_2(h.data_read),
            });
            sensors.push(SensorDump {
                stype: SType::Data,
                name: "Data Written".to_string(),
                display: fmt_0_2(h.data_written),
            });
            for (idx, t) in &h.temp_sensors {
                temps.push(Reading {
                    id: format!("{}/temperature/{}", hw_id, 1 + *idx),
                    name: format!("Temperature {}", idx + 1),
                    hardware_name: self.model.clone(),
                    group: HW_GROUP.to_string(),
                    value: Some(*t),
                });
                sensors.push(SensorDump {
                    stype: SType::Temperature,
                    name: format!("Temperature {}", idx + 1),
                    display: format!("{} °C", fmt_0_1(*t)),
                });
            }
        }

        // Disk performance -> Read / Write / Total Activity
        if let Some(perf) = read_disk_performance(self.handle) {
            let (bytes_read, bytes_written, read_time, write_time, idle_time, query_time) = perf;
            if !self.perf_started {
                self.perf_started = true;
                self.last_read = (read_time, query_time);
                self.last_write = (write_time, query_time);
                self.last_total = (idle_time, query_time);
            } else {
                let ur = perf_update(&mut self.last_read, read_time, query_time);
                let uw = perf_update(&mut self.last_write, write_time, query_time);
                let ut = perf_update(&mut self.last_total, idle_time, query_time);
                self.read_activity = ur;
                self.write_activity = uw;
                self.total_activity = 100.0 - ut;
            }
            let _ = (bytes_read, bytes_written);
        }
        sensors.push(SensorDump {
            stype: SType::Load,
            name: "Read Activity".to_string(),
            display: format!("{} %", fmt_0_1(self.read_activity as f32)),
        });
        sensors.push(SensorDump {
            stype: SType::Load,
            name: "Write Activity".to_string(),
            display: format!("{} %", fmt_0_1(self.write_activity as f32)),
        });
        sensors.push(SensorDump {
            stype: SType::Load,
            name: "Total Activity".to_string(),
            display: format!("{} %", fmt_0_1(self.total_activity.max(0.0) as f32)),
        });

        // Used Space
        if !self.drives.is_empty() {
            let mut total_size = 0u64;
            let mut total_free = 0u64;
            for drive in &self.drives {
                if let Some((total, free)) = disk_space(drive) {
                    total_size += total;
                    total_free += free;
                }
            }
            if total_size > 0 {
                let usage = 100.0 - (100.0 * total_free as f64 / total_size as f64);
                sensors.push(SensorDump {
                    stype: SType::Load,
                    name: "Used Space".to_string(),
                    display: format!("{} %", fmt_0_1(usage as f32)),
                });
            }
        }

        // Keep key reading order close to LHM (Used Space after data sensors).
        let mut ordered = Vec::with_capacity(sensors.len());
        let mut used_space = None;
        let mut loads = Vec::new();
        for s in sensors {
            if s.name == "Used Space" {
                used_space = Some(s);
            } else if s.stype == SType::Load {
                loads.push(s);
            } else {
                ordered.push(s);
            }
        }
        if let Some(u) = used_space {
            ordered.push(u);
        }
        ordered.extend(loads);

        (temps, ordered)
    }
}

impl Drop for Nvme {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.handle);
        }
    }
}

fn perf_update(state: &mut (u64, u64), value: u64, base: u64) -> f64 {
    let diff_value = value.wrapping_sub(state.0);
    let diff_time = base.wrapping_sub(state.1);
    state.0 = value;
    state.1 = base;
    if diff_time == 0 {
        return 0.0;
    }
    let mut result = 100.0 / diff_time as f64 * diff_value as f64;
    if result > 100.0 {
        result = 100.0;
    }
    result.max(0.0)
}

fn query_bus_type(handle: Handle) -> Option<u32> {
    let mut query = [0u8; 12];
    query[..4].copy_from_slice(&0u32.to_le_bytes()); // StorageDeviceProperty
    query[4..8].copy_from_slice(&0u32.to_le_bytes()); // PropertyStandardQuery
    let mut out = vec![0u8; 1024];
    let mut returned = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            query.as_ptr() as *const c_void,
            query.len() as u32,
            out.as_mut_ptr() as *mut c_void,
            out.len() as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 || returned < 36 {
        return None;
    }
    Some(u32::from_le_bytes([out[28], out[29], out[30], out[31]]))
}

fn nvme_ioctl(handle: Handle, data_type: u32, request_value: u32) -> Option<Vec<u8>> {
    let mut input = vec![0u8; 48 + 4096];
    input[0..4].copy_from_slice(&49u32.to_le_bytes()); // StorageAdapterProtocolSpecificProperty
    input[4..8].copy_from_slice(&0u32.to_le_bytes()); // PropertyStandardQuery
    // STORAGE_PROTOCOL_SPECIFIC_DATA starts at offset 8
    input[8..12].copy_from_slice(&3u32.to_le_bytes()); // ProtocolTypeNvme
    input[12..16].copy_from_slice(&data_type.to_le_bytes());
    input[16..20].copy_from_slice(&request_value.to_le_bytes());
    input[20..24].copy_from_slice(&0u32.to_le_bytes()); // SubValue
    input[24..28].copy_from_slice(&40u32.to_le_bytes()); // ProtocolDataOffset
    input[28..32].copy_from_slice(&4096u32.to_le_bytes()); // ProtocolDataLength

    let mut out = vec![0u8; 48 + 4096];
    let mut returned = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            input.as_ptr() as *const c_void,
            input.len() as u32,
            out.as_mut_ptr() as *mut c_void,
            out.len() as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let len = (returned as usize).max(48 + 512).min(out.len());
    Some(out[..len].to_vec())
}

fn nvme_identify_model(handle: Handle) -> Option<String> {
    let out = nvme_ioctl(handle, 1, 1)?; // Identify, CNS 1 (controller)
    if out.len() < 48 + 72 {
        return None;
    }
    let data = &out[48..];
    let model = ascii_trim(&data[24..64]);
    if model.is_empty() {
        Some("NVMe".to_string())
    } else {
        Some(model)
    }
}

fn nvme_fetch_health(handle: Handle) -> Option<HealthInfo> {
    let out = nvme_ioctl(handle, 2, 2)?; // LogPage, SMART/Health (0x02)
    if out.len() < 48 + 216 {
        return None;
    }
    let d = &out[48..];
    let le16 = |off: usize| u16::from_le_bytes([d[off], d[off + 1]]);
    let le64 = |off: usize| {
        u64::from_le_bytes([
            d[off],
            d[off + 1],
            d[off + 2],
            d[off + 3],
            d[off + 4],
            d[off + 5],
            d[off + 6],
            d[off + 7],
        ])
    };
    let kelvin_to_celsius = |k: u16| -> Option<f32> {
        if k > 0 {
            Some(k as f32 - 273.0)
        } else {
            None
        }
    };

    let composite_temp = kelvin_to_celsius(le16(1));
    let data_units_read = le64(32);
    let data_units_written = le64(48);

    let mut temp_sensors = Vec::new();
    for i in 0..8usize {
        let raw = le16(200 + i * 2);
        if raw > 0 {
            temp_sensors.push((i, raw as f32 - 273.0));
        }
    }

    Some(HealthInfo {
        composite_temp,
        available_spare: d[3] as f32,
        available_spare_threshold: d[4] as f32,
        percentage_used: d[5] as f32,
        data_read: (512.0 * data_units_read as f64 / 1e6) as f32,
        data_written: (512.0 * data_units_written as f64 / 1e6) as f32,
        temp_sensors,
    })
}

fn ascii_trim(bytes: &[u8]) -> String {
    let s: String = bytes
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| if (0x20..0x7F).contains(&b) { b as char } else { ' ' })
        .collect();
    s.trim().to_string()
}

fn read_disk_performance(handle: Handle) -> Option<(u64, u64, u64, u64, u64, u64)> {
    let mut out = [0u8; 128];
    let mut returned = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_DISK_PERFORMANCE,
            std::ptr::null(),
            0,
            out.as_mut_ptr() as *mut c_void,
            out.len() as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 || returned < 64 {
        return None;
    }
    let i64_at = |off: usize| -> u64 {
        u64::from_le_bytes([
            out[off],
            out[off + 1],
            out[off + 2],
            out[off + 3],
            out[off + 4],
            out[off + 5],
            out[off + 6],
            out[off + 7],
        ])
    };
    Some((i64_at(0), i64_at(8), i64_at(16), i64_at(24), i64_at(32), i64_at(56)))
}

fn find_logical_drives(disk_number: u32) -> Vec<String> {
    let mut drives = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for bit in 0..26u32 {
        if mask & (1 << bit) == 0 {
            continue;
        }
        let letter = (b'A' + bit as u8) as char;
        let vol_path = format!("\\\\.\\{}:", letter);
        let handle = unsafe {
            CreateFileW(
                wide(&vol_path).as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            continue;
        }
        let mut out = [0u8; 256];
        let mut returned = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
                std::ptr::null(),
                0,
                out.as_mut_ptr() as *mut c_void,
                out.len() as u32,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        unsafe { CloseHandle(handle) };
        if ok == 0 || returned < 8 {
            continue;
        }
        let count = u32::from_le_bytes([out[0], out[1], out[2], out[3]]) as usize;
        let mut matched = false;
        for i in 0..count.min(8) {
            let off = 8 + i * 24;
            if off + 24 > out.len() {
                break;
            }
            let disk = u32::from_le_bytes([out[off], out[off + 1], out[off + 2], out[off + 3]]);
            if disk == disk_number {
                matched = true;
                break;
            }
        }
        if matched {
            drives.push(format!("{}:\\", letter));
        }
    }
    drives
}

fn disk_space(root: &str) -> Option<(u64, u64)> {
    #[repr(C)]
    struct LargeInt(u64);
    let mut free_avail: i64 = 0;
    let mut total: i64 = 0;
    let mut free: i64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide(root).as_ptr(),
            &mut free_avail as *mut i64,
            &mut total as *mut i64,
            &mut free as *mut i64,
        )
    };
    if ok != 0 && total > 0 {
        Some((total as u64, free as u64))
    } else {
        None
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLogicalDrives() -> u32;
    fn GetDiskFreeSpaceExW(
        dir: *const u16,
        free_avail: *mut i64,
        total: *mut i64,
        free_total: *mut i64,
    ) -> i32;
}
