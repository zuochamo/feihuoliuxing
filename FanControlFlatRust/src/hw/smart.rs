use crate::win::*;
use std::ffi::c_void;

const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
const IOCTL_DISK_GET_LENGTH_INFO: u32 = 0x0007_405C;
const IOCTL_ATA_PASS_THROUGH: u32 = 0x0004_D014;
const BUS_TYPE_ATA: u32 = 3;
const BUS_TYPE_SATA: u32 = 11;
const BUS_TYPE_NVME: u32 = 17;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Health {
    Good,
    Warn,
    Bad,
    Unknown,
}

impl Health {
    pub fn label(self) -> &'static str {
        match self {
            Health::Good => "良好",
            Health::Warn => "警告",
            Health::Bad => "不良",
            Health::Unknown => "未知",
        }
    }
}

#[derive(Clone, Debug)]
pub struct SmartAttr {
    pub id: u8,
    pub name: String,
    pub value: u8,
    pub worst: u8,
    pub threshold: u8,
    pub raw: String,
}

#[derive(Clone, Debug)]
pub struct DiskInfo {
    pub index: u32,
    pub model: String,
    pub serial: String,
    pub firmware: String,
    pub bus: String,
    pub size_bytes: u64,
    pub letters: String,
    pub media: String,
    pub health: Health,
    pub temperature: Option<f32>,
    pub life_percent: Option<f32>,
    pub details: Vec<(String, String)>,
    pub smart: Vec<SmartAttr>,
    pub note: Option<String>,
}

struct Descriptor {
    vendor: String,
    product: String,
    revision: String,
    serial: String,
    bus_type: u32,
}

pub fn collect() -> Vec<DiskInfo> {
    let mut disks = Vec::new();
    for i in 0..16u32 {
        if let Some(d) = collect_one(i) {
            disks.push(d);
        }
    }
    disks
}

fn open_physical(index: u32) -> Option<Handle> {
    let path = format!("\\\\.\\PhysicalDrive{}", index);
    unsafe {
        let mut h = CreateFileW(
            wide(&path).as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        if h == INVALID_HANDLE_VALUE || h.is_null() {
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
        if h == INVALID_HANDLE_VALUE || h.is_null() {
            None
        } else {
            Some(h)
        }
    }
}

fn collect_one(index: u32) -> Option<DiskInfo> {
    let handle = open_physical(index)?;
    let desc = query_descriptor(handle);
    if desc.is_none() {
        unsafe { CloseHandle(handle) };
        return None;
    }
    let desc = desc.unwrap();
    let size_bytes = disk_length(handle).unwrap_or(0);
    let letters = find_logical_drives(index).join(" ");
    let bus_label = bus_name(desc.bus_type);
    let mut model = if !desc.product.is_empty() {
        desc.product.clone()
    } else {
        desc.vendor.clone()
    };
    let mut serial = desc.serial.clone();
    let mut firmware = desc.revision.clone();
    let mut media = media_label(handle, desc.bus_type);

    let mut health = Health::Unknown;
    let mut temperature = None;
    let mut life_percent = None;
    let mut details: Vec<(String, String)> = Vec::new();
    let mut smart: Vec<SmartAttr> = Vec::new();
    let mut note: Option<String> = None;

    match desc.bus_type {
        BUS_TYPE_NVME => {
            media = "固态硬盘 (SSD)".to_string();
            if let Some(id) = nvme_identify(handle) {
                let m = ascii_trim(&id[24..64]);
                if !m.is_empty() {
                    model = m;
                }
                let s = ascii_trim(&id[4..24]);
                if !s.is_empty() {
                    serial = s;
                }
                let f = ascii_trim(&id[64..72]);
                if !f.is_empty() {
                    firmware = f;
                }
            }
            match nvme_health(handle) {
                Some(log) => {
                    let info = parse_nvme_health(&log);
                    health = info.health;
                    temperature = info.temperature;
                    life_percent = info.life_percent;
                    details = info.details;
                }
                None => {
                    note = Some("无法读取 NVMe 健康日志（请以管理员身份运行）。".to_string());
                }
            }
        }
        BUS_TYPE_ATA | BUS_TYPE_SATA => {
            if let Some(mut attrs) = read_ata_smart(handle) {
                if let Some(th) = read_ata_thresholds(handle) {
                    for a in attrs.iter_mut() {
                        if let Some(t) = th.get(&a.id) {
                            a.threshold = *t;
                        }
                    }
                }
                let info = parse_ata_smart(&attrs);
                health = info.health;
                temperature = info.temperature;
                details = info.details;
                smart = attrs;
            } else {
                note = Some("无法读取 S.M.A.R.T. 数据（请以管理员身份运行，或设备不支持）。".to_string());
            }
        }
        _ => {
            note = Some(format!("暂不支持 {} 接口的 S.M.A.R.T. 读取。", bus_label));
        }
    }

    unsafe { CloseHandle(handle) };

    Some(DiskInfo {
        index,
        model: if model.is_empty() { format!("磁盘 {}", index) } else { model },
        serial,
        firmware,
        bus: bus_label.to_string(),
        size_bytes,
        letters,
        media,
        health,
        temperature,
        life_percent,
        details,
        smart,
        note,
    })
}

pub fn fmt_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0usize;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u <= 1 {
        format!("{:.0} {}", v, UNITS[u])
    } else if v >= 100.0 {
        format!("{:.1} {}", v, UNITS[u])
    } else {
        format!("{:.2} {}", v, UNITS[u])
    }
}

fn bus_name(bus: u32) -> &'static str {
    match bus {
        1 => "SCSI",
        2 => "ATAPI",
        3 => "ATA",
        4 => "IEEE 1394",
        6 => "Fibre Channel",
        7 => "USB",
        8 => "RAID",
        9 => "iSCSI",
        10 => "SAS",
        11 => "SATA",
        12 => "SD",
        13 => "MMC",
        14 => "Virtual",
        15 => "File-Backed Virtual",
        16 => "Storage Spaces",
        17 => "NVMe",
        _ => "未知",
    }
}

fn media_label(handle: Handle, bus: u32) -> String {
    if bus == BUS_TYPE_NVME {
        return "固态硬盘 (SSD)".to_string();
    }
    if let Some(seek) = query_seek_penalty(handle) {
        return if seek {
            "机械硬盘 (HDD)".to_string()
        } else {
            "固态硬盘 (SSD)".to_string()
        };
    }
    "—".to_string()
}

fn query_descriptor(handle: Handle) -> Option<Descriptor> {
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
    let u32_at = |off: usize| -> u32 {
        u32::from_le_bytes([out[off], out[off + 1], out[off + 2], out[off + 3]])
    };
    let str_at = |off: u32| -> String {
        let off = off as usize;
        if off == 0 || off >= out.len() {
            return String::new();
        }
        ascii_trim(&out[off..])
    };
    Some(Descriptor {
        vendor: str_at(u32_at(12)),
        product: str_at(u32_at(16)),
        revision: str_at(u32_at(20)),
        serial: str_at(u32_at(24)),
        bus_type: u32_at(28),
    })
}

fn query_seek_penalty(handle: Handle) -> Option<bool> {
    let mut query = [0u8; 12];
    query[..4].copy_from_slice(&7u32.to_le_bytes()); // StorageDeviceSeekPenaltyProperty
    query[4..8].copy_from_slice(&0u32.to_le_bytes());
    let mut out = [0u8; 16];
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
    if ok == 0 || returned < 9 {
        return None;
    }
    Some(out[8] != 0)
}

fn disk_length(handle: Handle) -> Option<u64> {
    let mut out = [0u8; 8];
    let mut returned = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_DISK_GET_LENGTH_INFO,
            std::ptr::null(),
            0,
            out.as_mut_ptr() as *mut c_void,
            out.len() as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 || returned < 8 {
        return None;
    }
    let v = i64::from_le_bytes(out);
    if v > 0 {
        Some(v as u64)
    } else {
        None
    }
}

fn find_logical_drives(disk_number: u32) -> Vec<String> {
    const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;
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
            drives.push(format!("{}:", letter));
        }
    }
    drives
}

// ======================= NVMe =======================

struct NvmeHealthParsed {
    health: Health,
    temperature: Option<f32>,
    life_percent: Option<f32>,
    details: Vec<(String, String)>,
}

fn nvme_ioctl(handle: Handle, data_type: u32, request_value: u32) -> Option<Vec<u8>> {
    let mut input = vec![0u8; 48 + 4096];
    input[0..4].copy_from_slice(&49u32.to_le_bytes()); // StorageAdapterProtocolSpecificProperty
    input[4..8].copy_from_slice(&0u32.to_le_bytes()); // PropertyStandardQuery
    input[8..12].copy_from_slice(&3u32.to_le_bytes()); // ProtocolTypeNvme
    input[12..16].copy_from_slice(&data_type.to_le_bytes());
    input[16..20].copy_from_slice(&request_value.to_le_bytes());
    input[20..24].copy_from_slice(&0u32.to_le_bytes());
    input[24..28].copy_from_slice(&40u32.to_le_bytes());
    input[28..32].copy_from_slice(&4096u32.to_le_bytes());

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

fn nvme_identify(handle: Handle) -> Option<Vec<u8>> {
    let out = nvme_ioctl(handle, 1, 1)?; // Identify, CNS 1 (controller)
    if out.len() < 48 + 72 {
        return None;
    }
    Some(out[48..].to_vec())
}

fn nvme_health(handle: Handle) -> Option<Vec<u8>> {
    let out = nvme_ioctl(handle, 2, 2)?; // LogPage, SMART/Health (0x02)
    if out.len() < 48 + 216 {
        return None;
    }
    Some(out[48..].to_vec())
}

fn parse_nvme_health(d: &[u8]) -> NvmeHealthParsed {
    let le16 = |off: usize| u16::from_le_bytes([d[off], d[off + 1]]);
    let le32 = |off: usize| u32::from_le_bytes([d[off], d[off + 1], d[off + 2], d[off + 3]]);
    let le64 = |off: usize| {
        let mut b = [0u8; 8];
        b.copy_from_slice(&d[off..off + 8]);
        u64::from_le_bytes(b)
    };
    let kelvin = |k: u16| -> Option<f32> {
        if k > 0 && k < 1000 {
            Some(k as f32 - 273.0)
        } else {
            None
        }
    };

    let cw = d[0];
    let temperature = kelvin(le16(1));
    let available_spare = d[3];
    let spare_threshold = d[4];
    let percentage_used = d[5];

    let data_read_units = le64(32);
    let data_written_units = le64(48);
    let data_read = data_read_units.saturating_mul(512_000);
    let data_written = data_written_units.saturating_mul(512_000);
    let host_read_cmds = le64(64);
    let host_write_cmds = le64(80);
    let busymin = le64(96);
    let power_cycles = le64(112);
    let power_hours = le64(128);
    let unsafe_shutdowns = le64(144);
    let media_errors = le64(160);
    let error_entries = le64(176);
    let warn_temp_min = le32(192);
    let crit_temp_min = le32(196);

    let cw_text = critical_warning_text(cw);
    let health = if cw != 0 || percentage_used >= 100 {
        Health::Bad
    } else if percentage_used >= 80 || (spare_threshold > 0 && available_spare <= spare_threshold) {
        Health::Warn
    } else {
        Health::Good
    };
    let life_percent = Some((100i32 - percentage_used as i32).clamp(0, 100) as f32);

    let mut details: Vec<(String, String)> = Vec::new();
    details.push(("严重警告".to_string(), cw_text));
    if let Some(t) = temperature {
        details.push(("温度".to_string(), format!("{:.1} °C", t)));
    }
    details.push(("可用备用块".to_string(), format!("{} %", available_spare)));
    details.push(("可用备用块阈值".to_string(), format!("{} %", spare_threshold)));
    details.push(("已用寿命".to_string(), format!("{} %", percentage_used)));
    details.push((
        "剩余寿命".to_string(),
        format!("{} %", life_percent.unwrap_or(0.0) as i32),
    ));
    details.push(("数据读取总计".to_string(), fmt_bytes(data_read)));
    details.push(("数据写入总计".to_string(), fmt_bytes(data_written)));
    details.push(("主机读取命令".to_string(), fmt_count(host_read_cmds)));
    details.push(("主机写入命令".to_string(), fmt_count(host_write_cmds)));
    details.push(("控制器忙时间".to_string(), fmt_minutes(busymin)));
    details.push(("通电次数".to_string(), fmt_count(power_cycles)));
    details.push(("通电时间".to_string(), fmt_hours(power_hours)));
    details.push(("不安全关机次数".to_string(), fmt_count(unsafe_shutdowns)));
    details.push(("介质与数据完整性错误".to_string(), fmt_count(media_errors)));
    details.push(("错误日志条目数".to_string(), fmt_count(error_entries)));
    details.push(("告警温度累计时间".to_string(), fmt_minutes(warn_temp_min as u64)));
    details.push(("严重温度累计时间".to_string(), fmt_minutes(crit_temp_min as u64)));
    for i in 0..8usize {
        if let Some(t) = kelvin(le16(200 + i * 2)) {
            details.push((format!("温度传感器 {}", i + 1), format!("{:.1} °C", t)));
        }
    }

    NvmeHealthParsed {
        health,
        temperature,
        life_percent,
        details,
    }
}

fn critical_warning_text(cw: u8) -> String {
    if cw == 0 {
        return "无".to_string();
    }
    let mut parts: Vec<&str> = Vec::new();
    if cw & 0x01 != 0 {
        parts.push("可用备用块低于阈值");
    }
    if cw & 0x02 != 0 {
        parts.push("温度超出阈值");
    }
    if cw & 0x04 != 0 {
        parts.push("可靠性降级");
    }
    if cw & 0x08 != 0 {
        parts.push("进入只读模式");
    }
    if cw & 0x10 != 0 {
        parts.push("备用电源失败");
    }
    if cw & 0x20 != 0 {
        parts.push("持久内存区域只读");
    }
    if parts.is_empty() {
        format!("0x{:02X}", cw)
    } else {
        format!("0x{:02X}（{}）", cw, parts.join("、"))
    }
}

fn fmt_count(v: u64) -> String {
    let s = v.to_string();
    let mut out = String::new();
    let bytes = s.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(*b as char);
    }
    out
}

fn fmt_hours(h: u64) -> String {
    format!("{} 小时 ({} 天)", h, h / 24)
}

fn fmt_minutes(m: u64) -> String {
    if m >= 60 {
        format!("{} 分钟 ({} 小时 {} 分)", m, m / 60, m % 60)
    } else {
        format!("{} 分钟", m)
    }
}

// ======================= ATA / SATA SMART =======================

struct AtaSmartParsed {
    health: Health,
    temperature: Option<f32>,
    details: Vec<(String, String)>,
}

fn parse_ata_smart(attrs: &[SmartAttr]) -> AtaSmartParsed {
    let raw_of = |id: u8| -> Option<u64> {
        attrs.iter().find(|a| a.id == id).and_then(|a| {
            let t = a.raw.trim_end_matches(" °C");
            t.parse::<u64>().ok()
        })
    };
    let temp = raw_of(194).or_else(|| raw_of(190)).map(|v| (v & 0xFF) as f32);
    let power_hours = raw_of(9);
    let power_cycles = raw_of(12);
    let written_lba = raw_of(241);
    let read_lba = raw_of(242);

    let mut failed = false;
    for a in attrs {
        if a.threshold > 0 && a.value > 0 && a.value <= a.threshold {
            failed = true;
            break;
        }
    }
    let mut warn = false;
    for id in [5u8, 187, 197, 198, 199] {
        if raw_of(id).unwrap_or(0) > 0 {
            warn = true;
        }
    }
    if let Some(t) = temp {
        if t >= 65.0 {
            failed = true;
        } else if t >= 55.0 {
            warn = true;
        }
    }
    let health = if failed {
        Health::Bad
    } else if warn {
        Health::Warn
    } else if attrs.is_empty() {
        Health::Unknown
    } else {
        Health::Good
    };

    let mut details: Vec<(String, String)> = Vec::new();
    if let Some(t) = temp {
        details.push(("温度".to_string(), format!("{:.0} °C", t)));
    }
    if let Some(h) = power_hours {
        details.push(("通电时间".to_string(), fmt_hours(h)));
    }
    if let Some(c) = power_cycles {
        details.push(("通电次数".to_string(), fmt_count(c)));
    }
    if let Some(l) = written_lba {
        details.push(("主机写入量总计".to_string(), fmt_bytes(l.saturating_mul(512))));
    }
    if let Some(l) = read_lba {
        details.push(("主机读取量总计".to_string(), fmt_bytes(l.saturating_mul(512))));
    }

    AtaSmartParsed {
        health,
        temperature: temp,
        details,
    }
}

#[repr(C)]
struct AtaPassThroughEx {
    length: u16,
    ata_flags: u16,
    path_id: u8,
    target_id: u8,
    t_length: u8,
    reserved_as_uchar: u8,
    data_transfer_length: u32,
    time_out_value: u32,
    reserved_as_ulong: u32,
    data_buffer_offset: usize,
    previous_task_file: [u8; 8],
    current_task_file: [u8; 8],
}

fn ata_smart_cmd(handle: Handle, feature: u8) -> Option<[u8; 512]> {
    let mut raw = vec![0u8; 48 + 512];
    let hdr = AtaPassThroughEx {
        length: std::mem::size_of::<AtaPassThroughEx>() as u16,
        ata_flags: 0x03, // ATA_FLAGS_DRDY_REQUIRED | ATA_FLAGS_DATA_IN
        path_id: 0,
        target_id: 0,
        t_length: 1,
        reserved_as_uchar: 0,
        data_transfer_length: 512,
        time_out_value: 5,
        reserved_as_ulong: 0,
        data_buffer_offset: 48,
        previous_task_file: [0; 8],
        current_task_file: [feature, 0x01, 0x4F, 0xC2, 0xA0, 0xA0, 0xB0, 0x00],
    };
    let hdr_len = std::mem::size_of::<AtaPassThroughEx>();
    if hdr_len != 48 {
        return None;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(
            &hdr as *const AtaPassThroughEx as *const u8,
            raw.as_mut_ptr(),
            hdr_len,
        );
    }
    let mut returned = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_ATA_PASS_THROUGH,
            raw.as_ptr() as *const c_void,
            raw.len() as u32,
            raw.as_mut_ptr() as *mut c_void,
            raw.len() as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let mut out = [0u8; 512];
    out.copy_from_slice(&raw[48..560]);
    Some(out)
}

fn read_ata_smart(handle: Handle) -> Option<Vec<SmartAttr>> {
    let data = ata_smart_cmd(handle, 0xD0)?; // SMART READ DATA
    Some(parse_smart_attributes(&data))
}

fn read_ata_thresholds(handle: Handle) -> Option<std::collections::HashMap<u8, u8>> {
    let data = ata_smart_cmd(handle, 0xD1)?; // SMART READ THRESHOLDS
    let mut map = std::collections::HashMap::new();
    for i in 0..30usize {
        let off = 2 + i * 12;
        let id = data[off];
        if id == 0 {
            continue;
        }
        // 每个阈值描述符：ID(0)、阈值(1)、保留(2-11)。
        map.insert(id, data[off + 1]);
    }
    Some(map)
}

fn parse_smart_attributes(data: &[u8; 512]) -> Vec<SmartAttr> {
    let mut attrs = Vec::new();
    for i in 0..30usize {
        let off = 2 + i * 12;
        let id = data[off];
        if id == 0 {
            continue;
        }
        let value = data[off + 3];
        let worst = data[off + 4];
        let raw_bytes = &data[off + 5..off + 11];
        let raw_num = (raw_bytes[0] as u64)
            | ((raw_bytes[1] as u64) << 8)
            | ((raw_bytes[2] as u64) << 16)
            | ((raw_bytes[3] as u64) << 24)
            | ((raw_bytes[4] as u64) << 32)
            | ((raw_bytes[5] as u64) << 40);
        let raw = if id == 194 || id == 190 {
            format!("{} °C", raw_num & 0xFF)
        } else {
            raw_num.to_string()
        };
        attrs.push(SmartAttr {
            id,
            name: smart_attr_name(id).to_string(),
            value,
            worst,
            threshold: 0,
            raw,
        });
    }
    attrs
}

fn smart_attr_name(id: u8) -> &'static str {
    match id {
        1 => "读取错误率",
        2 => "吞吐性能",
        3 => "起转时间",
        4 => "启停次数",
        5 => "重新分配扇区计数",
        6 => "读取通道裕度",
        7 => "寻道错误率",
        8 => "寻道时间性能",
        9 => "通电时间",
        10 => "起转重试次数",
        11 => "校准重试次数",
        12 => "通电周期计数",
        13 => "软读取错误率",
        160 => "无法校正的扇区数",
        161 => "有效备用块",
        163 => "有效备用块计数",
        167 => "写入错误率",
        168 => "SATA PHY 错误计数",
        169 => "坏块计数",
        170 => "可用备用空间",
        171 => "程序失败计数",
        172 => "擦除失败计数",
        173 => "磨损均衡计数",
        174 => "意外断电计数",
        175 => "上电失败计数",
        176 => "擦除失败计数",
        177 => "磨损范围差值",
        179 => "已用备用块计数",
        180 => "未使用的保留块总数",
        181 => "编程失败计数",
        182 => "擦除失败计数",
        183 => "运行时坏块",
        184 => "端到端错误",
        185 => "磁头健康",
        187 => "报告的不可纠正错误",
        188 => "指令超时",
        189 => "高飞写入",
        190 => "气流温度",
        191 => "G-Sense 错误率",
        192 => "断电缩回计数",
        193 => "负载循环计数",
        194 => "温度",
        195 => "硬件 ECC 恢复计数",
        196 => "重新分配事件计数",
        197 => "当前待映射扇区计数",
        198 => "离线无法纠正扇区计数",
        199 => "UDMA CRC 错误计数",
        200 => "多区域错误率",
        201 => "软错误率",
        202 => "数据地址标记错误率",
        204 => "软读取错误",
        205 => "热抖动错误率",
        221 => "磁盘移位错误率",
        222 => "加载/卸载重试计数",
        223 => "加载/卸载重试",
        224 => "负载摩擦",
        225 => "加载/卸载循环次数",
        226 => "加载时间",
        228 => "断电缩回计数",
        231 => "温度",
        232 => "可用保留空间",
        233 => "介质磨损指示器",
        234 => "可用保留空间",
        235 => "上电小时数",
        241 => "主机写入量总计",
        242 => "主机读取量总计",
        _ => "供应商特定",
    }
}

fn ascii_trim(bytes: &[u8]) -> String {
    let s: String = bytes
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| {
            if (0x20..0x7F).contains(&b) {
                b as char
            } else {
                ' '
            }
        })
        .collect();
    s.trim().to_string()
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLogicalDrives() -> u32;
}
