use crate::ring0::Ring0;
use crate::win::*;
use std::ffi::c_void;

const DISPLAY_CLASS: &str = "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}";
const PMLOG_SENSORS: usize = 256;

// ======================= Public data =======================

#[derive(Clone, Default)]
pub struct GpuStatic {
    pub name: String,
    pub codename: String,
    pub revision: String,
    pub technology: String,
    pub release_date: String,
    pub bios_version: String,
    pub device_id: String,
    pub subvendor: String,
    pub bus_interface: String,
    pub memory_type: String,
    pub memory_size: String,
    pub gpu_clock: String,
    pub memory_clock: String,
    pub driver_version: String,
    pub driver_date: String,
    pub driver_type: String,
    pub driver_provider: String,
}

#[derive(Clone, Default)]
pub struct GpuSensor {
    pub label: String,
    pub value: String,
    pub min: String,
    pub max: String,
    pub history: Vec<f32>,
}

#[derive(Clone, Default)]
pub struct GpuzData {
    pub info: GpuStatic,
    pub sensors: Vec<GpuSensor>,
    pub adl_ok: bool,
    pub note: String,
}

// ======================= Static info =======================

#[derive(Default)]
struct RegGpu {
    driver_version: Option<String>,
    driver_date: Option<String>,
    provider: Option<String>,
    bios: Option<String>,
    matching: Option<String>,
    pnp: Option<String>,
    vram: Option<u64>,
}

impl GpuStatic {
    pub fn collect(r0: Option<&Ring0>, gpu_name: Option<&str>, codename: &str, mem_kind: &str) -> GpuStatic {
        let mut info = GpuStatic {
            name: "未检测到显卡".to_string(),
            codename: dash(codename),
            revision: "—".to_string(),
            technology: "—".to_string(),
            release_date: "—".to_string(),
            bios_version: "—".to_string(),
            device_id: "—".to_string(),
            subvendor: "—".to_string(),
            bus_interface: "—".to_string(),
            memory_type: dash(mem_kind),
            memory_size: "—".to_string(),
            gpu_clock: "—".to_string(),
            memory_clock: "—".to_string(),
            driver_version: "—".to_string(),
            driver_date: "—".to_string(),
            driver_type: "—".to_string(),
            driver_provider: "—".to_string(),
        };
        let Some(raw_name) = gpu_name else {
            return info;
        };
        let clean = clean_name(raw_name);
        info.name = clean.clone();
        if !codename.is_empty() && codename != "—" {
            let (tech, year) = technology_for(codename);
            info.technology = tech.to_string();
            info.release_date = year.to_string();
        }
        let reg = read_reg_gpu(raw_name);
        if let Some(v) = reg.driver_version {
            info.driver_version = v;
        }
        if let Some(d) = reg.driver_date {
            info.driver_date = fmt_driver_date(&d);
        }
        let provider = reg.provider.unwrap_or_default();
        if !provider.is_empty() {
            info.driver_provider = provider.clone();
            info.driver_type = driver_type_for(&provider, &clean);
        }
        if let Some(b) = reg.bios {
            if !b.is_empty() {
                info.bios_version = b;
            }
        }
        if let Some(vram) = reg.vram {
            info.memory_size = fmt_bytes(vram);
        }
        let mut vendor_id: Option<u16> = None;
        let mut device_id: Option<u16> = None;
        if let Some(m) = reg.matching.as_deref() {
            let (ven, dev, rev) = parse_matching(m);
            if let Some(r) = rev {
                info.revision = format!("{:02X}", r);
            }
            vendor_id = ven;
            device_id = dev;
            if let (Some(v), Some(d)) = (ven, dev) {
                let pnp = reg
                    .pnp
                    .clone()
                    .or_else(|| find_pnp_id(v, d));
                let (sub_ven, sub_dev) = pnp
                    .as_deref()
                    .map(parse_subsys)
                    .unwrap_or((None, None));
                let mut text = format!("{:04X} {:04X}", v, d);
                if let (Some(sv), Some(sd)) = (sub_ven, sub_dev) {
                    text.push_str(&format!(" - {:04X} {:04X}", sv, sd));
                    info.subvendor = subvendor_name(sv);
                }
                info.device_id = text;
            }
        }
        if let (Some(r), Some(v), Some(d)) = (r0, vendor_id, device_id) {
            if let Some(link) = read_pcie(r, v, d) {
                info.bus_interface = link;
            }
        }
        info
    }
}

fn dash(s: &str) -> String {
    let t = s.trim();
    if t.is_empty() {
        "—".to_string()
    } else {
        t.to_string()
    }
}

fn clean_name(raw: &str) -> String {
    raw.replace("(TM)", "")
        .replace("(R)", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn technology_for(codename: &str) -> (&'static str, &'static str) {
    match codename {
        "Renoir" | "Lucienne" => ("7 nm", "2020"),
        "Cezanne" | "Barcelo" => ("7 nm", "2021"),
        "Rembrandt" | "Rembrandt-R" => ("6 nm", "2022"),
        "Raphael" => ("5 nm", "2022"),
        "Phoenix" | "Phoenix2" => ("4 nm", "2023"),
        "Hawk Point" => ("4 nm", "2024"),
        "Strix Point" | "Krackan Point" => ("4 nm", "2024"),
        "Vermeer" => ("7 nm", "2020"),
        "Matisse" => ("7 nm", "2019"),
        "Picasso" => ("12 nm", "2019"),
        "Raven Ridge" | "Raven2" => ("14 nm", "2018"),
        _ => ("—", "—"),
    }
}

fn read_reg_gpu(raw_name: &str) -> RegGpu {
    let mut out = RegGpu::default();
    let clean = clean_name(raw_name);
    for sub in reg_enum_subkeys(HKEY_LOCAL_MACHINE, DISPLAY_CLASS) {
        if !sub.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let path = format!("{}\\{}", DISPLAY_CLASS, sub);
        let Some(desc) = reg_read_string(HKEY_LOCAL_MACHINE, &path, "DriverDesc") else {
            continue;
        };
        if desc != raw_name && clean_name(&desc) != clean {
            continue;
        }
        out.driver_version = reg_read_string(HKEY_LOCAL_MACHINE, &path, "DriverVersion");
        out.driver_date = reg_read_string(HKEY_LOCAL_MACHINE, &path, "DriverDate");
        out.provider = reg_read_string(HKEY_LOCAL_MACHINE, &path, "ProviderName");
        out.matching = reg_read_string(HKEY_LOCAL_MACHINE, &path, "MatchingDeviceId");
        out.pnp = reg_read_string(HKEY_LOCAL_MACHINE, &path, "PNPDeviceID");
        if let Some((bytes, _)) = reg_read_bytes(HKEY_LOCAL_MACHINE, &path, "HardwareInformation.BiosString") {
            let s = decode_utf16_bytes(&bytes);
            if !s.is_empty() {
                out.bios = Some(s);
            }
        }
        for value in ["HardwareInformation.qwMemorySize", "HardwareInformation.MemorySize"] {
            if let Some((bytes, _)) = reg_read_bytes(HKEY_LOCAL_MACHINE, &path, value) {
                if bytes.len() >= 8 {
                    out.vram = Some(u64::from_le_bytes(bytes[..8].try_into().unwrap_or([0; 8])));
                } else if bytes.len() == 4 {
                    out.vram = Some(u32::from_le_bytes(bytes[..4].try_into().unwrap_or([0; 4])) as u64);
                }
                if out.vram.unwrap_or(0) > 0 {
                    break;
                }
            }
        }
        break;
    }
    out
}

fn decode_utf16_bytes(bytes: &[u8]) -> String {
    let words: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&w| w != 0)
        .collect();
    String::from_utf16_lossy(&words).trim().to_string()
}

fn hex_after(s: &str, tag: &str, digits: usize) -> Option<u32> {
    let upper = s.to_uppercase();
    let pos = upper.find(tag)?;
    let rest = &upper[pos + tag.len()..];
    let hex: String = rest
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .take(digits)
        .collect();
    if hex.len() < digits {
        return None;
    }
    u32::from_str_radix(&hex, 16).ok()
}

fn parse_matching(s: &str) -> (Option<u16>, Option<u16>, Option<u32>) {
    let ven = hex_after(s, "VEN_", 4).map(|v| v as u16);
    let dev = hex_after(s, "DEV_", 4).map(|v| v as u16);
    let rev = hex_after(s, "REV_", 2);
    (ven, dev, rev)
}

fn parse_subsys(pnp: &str) -> (Option<u16>, Option<u16>) {
    let Some(v) = hex_after(pnp, "SUBSYS_", 8) else {
        return (None, None);
    };
    let sub_dev = (v >> 16) as u16;
    let sub_ven = (v & 0xFFFF) as u16;
    (Some(sub_ven), Some(sub_dev))
}

const PCI_ENUM_KEY: &str = "SYSTEM\\CurrentControlSet\\Enum\\PCI";

fn find_pnp_id(vendor: u16, device: u16) -> Option<String> {
    let prefix = format!("VEN_{:04X}&DEV_{:04X}", vendor, device);
    for sub in reg_enum_subkeys(HKEY_LOCAL_MACHINE, PCI_ENUM_KEY) {
        if sub.to_uppercase().starts_with(&prefix) && sub.to_uppercase().contains("&SUBSYS_") {
            return Some(sub);
        }
    }
    None
}

fn subvendor_name(id: u16) -> String {
    match id {
        0x1002 => "AMD / ATI".to_string(),
        0x10DE => "NVIDIA".to_string(),
        0x8086 => "Intel".to_string(),
        _ => format!("{:04X}", id),
    }
}

fn driver_type_for(provider: &str, name: &str) -> String {
    let lower = format!("{} {}", provider, name).to_lowercase();
    if lower.contains("advanced micro devices") || lower.contains("amd") || lower.contains("radeon") || lower.contains("ati ") {
        "AMD Radeon Graphics Driver".to_string()
    } else if lower.contains("nvidia") {
        "NVIDIA Graphics Driver".to_string()
    } else if lower.contains("intel") {
        "Intel Graphics Driver".to_string()
    } else if provider.trim().is_empty() {
        "—".to_string()
    } else {
        provider.to_string()
    }
}

fn fmt_bytes(b: u64) -> String {
    if b >= 1 << 30 {
        format!("{:.1} GB", b as f64 / (1u64 << 30) as f64)
    } else if b >= 1 << 20 {
        format!("{} MB", b >> 20)
    } else if b == 0 {
        "—".to_string()
    } else {
        format!("{} KB", b >> 10)
    }
}

fn fmt_driver_date(d: &str) -> String {
    let parts: Vec<&str> = d.split(|c| c == '-' || c == '/').collect();
    if parts.len() == 3 {
        if let (Ok(a), Ok(b), Ok(c)) = (
            parts[0].trim().parse::<u32>(),
            parts[1].trim().parse::<u32>(),
            parts[2].trim().parse::<u32>(),
        ) {
            let (m, day, y) = if parts[0].trim().len() <= 2 && parts[1].trim().len() <= 2 {
                (a, b, c)
            } else {
                (b, c, a)
            };
            if (1..=12).contains(&m) && (1..=31).contains(&day) && y >= 1990 {
                return format!("{:04}-{:02}-{:02}", y, m, day);
            }
        }
    }
    d.to_string()
}

// ======================= PCIe link =======================

fn read_pcie(r0: &Ring0, vendor: u16, device: u16) -> Option<String> {
    let mut found: Option<u32> = None;
    'outer: for bus in 0u32..16 {
        for dev in 0u32..32 {
            let base = (bus << 8) | (dev << 3);
            let id0 = match r0.pci_read(base, 0x00) {
                Some(v) => v,
                None => continue,
            };
            if id0 == 0xFFFF_FFFF || id0 == 0 {
                continue;
            }
            let multi = ((r0.pci_read(base, 0x0C).unwrap_or(0) >> 16) & 0x80) != 0;
            let funcs = if multi { 8 } else { 1 };
            for func in 0..funcs {
                let addr = base | func;
                let id = if func == 0 {
                    id0
                } else {
                    match r0.pci_read(addr, 0x00) {
                        Some(v) => v,
                        None => continue,
                    }
                };
                if id == 0xFFFF_FFFF || id == 0 {
                    continue;
                }
                if (id & 0xFFFF) as u16 == vendor && (id >> 16) as u16 == device {
                    found = Some(addr);
                    break 'outer;
                }
            }
        }
    }
    let addr = found?;
    let status = (r0.pci_read(addr, 0x04)? >> 16) as u16;
    if status & 0x10 == 0 {
        return None;
    }
    let mut ptr = (r0.pci_read(addr, 0x34)? & 0xFC) as u8;
    for _ in 0..16 {
        if ptr < 0x40 {
            break;
        }
        let cap = r0.pci_read(addr, ptr)?;
        if cap & 0xFF == 0x10 {
            let link_caps = r0.pci_read(addr, ptr.wrapping_add(0x0C))?;
            // Link Control (low 16 bits) and Link Status (high 16 bits) share one dword at +0x10.
            let link_status = r0.pci_read(addr, ptr.wrapping_add(0x10))? >> 16;
            let max_speed = link_caps & 0x0F;
            let max_width = (link_caps >> 4) & 0x3F;
            let cur_speed = link_status & 0x0F;
            let cur_width = (link_status >> 4) & 0x3F;
            let max_gen = pcie_gen(max_speed);
            let cur_gen = pcie_gen(cur_speed);
            return Some(format!(
                "PCIe x{} {} @ x{} {}",
                max_width, max_gen, cur_width, cur_gen
            ));
        }
        ptr = ((cap >> 8) & 0xFC) as u8;
        if ptr == 0 {
            break;
        }
    }
    None
}

fn pcie_gen(speed: u32) -> &'static str {
    match speed {
        1 => "1.0",
        2 => "2.0",
        3 => "3.0",
        4 => "4.0",
        5 => "5.0",
        6 => "6.0",
        _ => "?",
    }
}

// ======================= ADL PMLog =======================

type AdlCreate = unsafe extern "C" fn(unsafe extern "C" fn(i32) -> *mut c_void, i32, *mut *mut c_void) -> i32;
type AdlDestroy = unsafe extern "C" fn(*mut c_void) -> i32;
type AdlNumAdapters = unsafe extern "C" fn(*mut c_void, *mut i32) -> i32;
type AdlActiveGet = unsafe extern "C" fn(*mut c_void, i32, *mut i32) -> i32;
type AdlQueryPmlog = unsafe extern "C" fn(*mut c_void, i32, *mut AdlPmlogOutput) -> i32;

#[repr(C)]
#[derive(Clone, Copy)]
struct AdlSingleSensor {
    supported: i32,
    value: i32,
}

#[repr(C)]
struct AdlPmlogOutput {
    size: i32,
    sensors: [AdlSingleSensor; PMLOG_SENSORS],
}

fn empty_pmlog() -> AdlPmlogOutput {
    AdlPmlogOutput {
        size: (4 + PMLOG_SENSORS * 8) as i32,
        sensors: [AdlSingleSensor { supported: 0, value: 0 }; PMLOG_SENSORS],
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn GetProcessHeap() -> Handle;
    fn HeapAlloc(heap: Handle, flags: u32, bytes: usize) -> *mut c_void;
}

unsafe extern "C" fn adl_malloc(size: i32) -> *mut c_void {
    let heap = GetProcessHeap();
    if heap.is_null() || size <= 0 {
        return std::ptr::null_mut();
    }
    HeapAlloc(heap, 0, size as usize)
}

struct Adl {
    lib: Handle,
    ctx: *mut c_void,
    adapter: i32,
    destroy: AdlDestroy,
    query: AdlQueryPmlog,
}

impl Adl {
    fn open() -> Option<Adl> {
        unsafe {
            let lib = LoadLibraryW(wide("atiadlxx.dll").as_ptr());
            if lib.is_null() {
                return None;
            }
            let sym = |name: &str| -> *const c_void {
                let mut bytes = name.as_bytes().to_vec();
                bytes.push(0);
                GetProcAddress(lib, bytes.as_ptr())
            };
            let (p_create, p_destroy, p_num, p_active, p_query) = (
                sym("ADL2_Main_Control_Create"),
                sym("ADL2_Main_Control_Destroy"),
                sym("ADL2_Adapter_NumberOfAdapters_Get"),
                sym("ADL2_Adapter_Active_Get"),
                sym("ADL2_New_QueryPMLogData_Get"),
            );
            if p_create.is_null() || p_destroy.is_null() || p_num.is_null() || p_active.is_null() || p_query.is_null() {
                FreeLibrary(lib);
                return None;
            }
            let create: AdlCreate = std::mem::transmute(p_create);
            let destroy: AdlDestroy = std::mem::transmute(p_destroy);
            let num_fn: AdlNumAdapters = std::mem::transmute(p_num);
            let active_fn: AdlActiveGet = std::mem::transmute(p_active);
            let query_fn: AdlQueryPmlog = std::mem::transmute(p_query);

            let mut ctx: *mut c_void = std::ptr::null_mut();
            if create(adl_malloc, 1, &mut ctx) != 0 || ctx.is_null() {
                FreeLibrary(lib);
                return None;
            }
            let mut num = 0i32;
            if num_fn(ctx, &mut num) != 0 || num <= 0 {
                destroy(ctx);
                FreeLibrary(lib);
                return None;
            }
            let mut chosen: Option<i32> = None;
            for i in 0..num {
                let mut active = 0i32;
                if active_fn(ctx, i, &mut active) != 0 || active == 0 {
                    continue;
                }
                let mut out = empty_pmlog();
                if query_fn(ctx, i, &mut out) == 0 {
                    chosen = Some(i);
                    break;
                }
            }
            let Some(adapter) = chosen else {
                destroy(ctx);
                FreeLibrary(lib);
                return None;
            };
            Some(Adl {
                lib,
                ctx,
                adapter,
                destroy,
                query: query_fn,
            })
        }
    }

    fn read(&self) -> Option<AdlPmlogOutput> {
        let mut out = empty_pmlog();
        let rc = unsafe { (self.query)(self.ctx, self.adapter, &mut out) };
        if rc == 0 {
            Some(out)
        } else {
            None
        }
    }
}

impl Drop for Adl {
    fn drop(&mut self) {
        unsafe {
            (self.destroy)(self.ctx);
            FreeLibrary(self.lib);
        }
    }
}

// ======================= Sensor definitions =======================

#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Mhz,
    Celsius,
    Volt,
    Watt,
    Ampere,
    Percent,
    Rpm,
    Raw,
}

impl Unit {
    fn format(self, raw: i32) -> String {
        match self {
            Unit::Mhz => format!("{} MHz", raw),
            Unit::Celsius => format!("{} °C", raw),
            Unit::Volt => format!("{:.3} V", raw as f32 / 1000.0),
            Unit::Watt => format!("{} W", raw),
            Unit::Ampere => format!("{} A", raw),
            Unit::Percent => format!("{} %", raw),
            Unit::Rpm => format!("{} RPM", raw),
            Unit::Raw => format!("{}", raw),
        }
    }
    fn divisor(self) -> f32 {
        match self {
            Unit::Volt => 1000.0,
            _ => 1.0,
        }
    }
}

struct SensorDef {
    idx: usize,
    label: &'static str,
    unit: Unit,
}

const SENSOR_DEFS: &[SensorDef] = &[
    SensorDef { idx: 1, label: "GPU 时钟", unit: Unit::Mhz },
    SensorDef { idx: 2, label: "显存时钟", unit: Unit::Mhz },
    SensorDef { idx: 3, label: "SoC 时钟", unit: Unit::Mhz },
    SensorDef { idx: 4, label: "UVD 时钟", unit: Unit::Mhz },
    SensorDef { idx: 5, label: "UVD 时钟 2", unit: Unit::Mhz },
    SensorDef { idx: 6, label: "VCE 时钟", unit: Unit::Mhz },
    SensorDef { idx: 7, label: "VCN 时钟", unit: Unit::Mhz },
    SensorDef { idx: 8, label: "GPU 温度", unit: Unit::Celsius },
    SensorDef { idx: 9, label: "显存温度", unit: Unit::Celsius },
    SensorDef { idx: 10, label: "VR VDDC 温度", unit: Unit::Celsius },
    SensorDef { idx: 11, label: "VR MVDD 温度", unit: Unit::Celsius },
    SensorDef { idx: 12, label: "液冷温度", unit: Unit::Celsius },
    SensorDef { idx: 13, label: "PLX 温度", unit: Unit::Celsius },
    SensorDef { idx: 14, label: "风扇转速", unit: Unit::Rpm },
    SensorDef { idx: 15, label: "风扇占空比", unit: Unit::Percent },
    SensorDef { idx: 16, label: "SoC 电压", unit: Unit::Volt },
    SensorDef { idx: 17, label: "SoC 功耗", unit: Unit::Watt },
    SensorDef { idx: 18, label: "SoC 电流", unit: Unit::Ampere },
    SensorDef { idx: 19, label: "GPU 负载", unit: Unit::Percent },
    SensorDef { idx: 20, label: "显存控制器负载", unit: Unit::Percent },
    SensorDef { idx: 21, label: "GPU 核心电压", unit: Unit::Volt },
    SensorDef { idx: 22, label: "显存电压", unit: Unit::Volt },
    SensorDef { idx: 23, label: "ASIC 功耗", unit: Unit::Watt },
    SensorDef { idx: 24, label: "VR SoC 温度", unit: Unit::Celsius },
    SensorDef { idx: 25, label: "VR MVDD0 温度", unit: Unit::Celsius },
    SensorDef { idx: 26, label: "VR MVDD1 温度", unit: Unit::Celsius },
    SensorDef { idx: 27, label: "GPU 热点温度", unit: Unit::Celsius },
    SensorDef { idx: 28, label: "GPU 核心温度", unit: Unit::Celsius },
    SensorDef { idx: 29, label: "SoC 温度", unit: Unit::Celsius },
    SensorDef { idx: 30, label: "GFX 功耗", unit: Unit::Watt },
    SensorDef { idx: 31, label: "GFX 电流", unit: Unit::Ampere },
    SensorDef { idx: 32, label: "CPU 温度 (ADL)", unit: Unit::Celsius },
    SensorDef { idx: 33, label: "CPU 功耗 (ADL)", unit: Unit::Watt },
    SensorDef { idx: 34, label: "CPU 时钟 (ADL)", unit: Unit::Mhz },
    SensorDef { idx: 35, label: "降频状态", unit: Unit::Raw },
    SensorDef { idx: 36, label: "VCN1 时钟 1", unit: Unit::Mhz },
    SensorDef { idx: 37, label: "VCN1 时钟 2", unit: Unit::Mhz },
    SensorDef { idx: 38, label: "CPU 节能偏移", unit: Unit::Percent },
    SensorDef { idx: 39, label: "DGPU 节能偏移", unit: Unit::Percent },
    SensorDef { idx: 40, label: "PCIe 速率", unit: Unit::Raw },
    SensorDef { idx: 41, label: "PCIe 通道数", unit: Unit::Raw },
];

const HISTORY_LEN: usize = 64;

pub struct GpuCollector {
    base: GpuStatic,
    adl: Option<Adl>,
    adl_expected: bool,
    minmax: Vec<(i32, i32)>,
    history: Vec<Vec<f32>>,
}

impl GpuCollector {
    pub fn new(base: GpuStatic, adl_expected: bool) -> GpuCollector {
        GpuCollector {
            base,
            adl: if adl_expected { Adl::open() } else { None },
            adl_expected,
            minmax: vec![(i32::MAX, i32::MIN); PMLOG_SENSORS],
            history: vec![Vec::new(); PMLOG_SENSORS],
        }
    }

    pub fn poll(&mut self) -> GpuzData {
        let mut data = GpuzData {
            info: self.base.clone(),
            sensors: Vec::new(),
            adl_ok: false,
            note: String::new(),
        };
        let output = match self.adl.as_ref() {
            Some(adl) => adl.read(),
            None => None,
        };
        let Some(out) = output else {
            data.note = if !self.adl_expected {
                "当前主显卡不是 AMD 显卡，AMD ADL 实时传感器不可用；可查看「显卡」页的独显/核显参数，或在硬件信息页查看系统级 GPU 负载。"
                    .to_string()
            } else if self.adl.is_some() {
                "ADL PMLog 查询失败，无法读取显卡实时传感器。".to_string()
            } else {
                "未找到 AMD Display Library（atiadlxx.dll）或当前显卡驱动不支持 PMLog，实时传感器不可用。".to_string()
            };
            return data;
        };
        data.adl_ok = true;
        for def in SENSOR_DEFS {
            let sensor = &out.sensors[def.idx];
            if sensor.supported == 0 {
                continue;
            }
            let raw = sensor.value;
            let mm = &mut self.minmax[def.idx];
            if raw < mm.0 {
                mm.0 = raw;
            }
            if raw > mm.1 {
                mm.1 = raw;
            }
            let low = mm.0;
            let high = mm.1;
            let hist = &mut self.history[def.idx];
            hist.push(raw as f32 / def.unit.divisor());
            if hist.len() > HISTORY_LEN {
                hist.remove(0);
            }
            data.sensors.push(GpuSensor {
                label: def.label.to_string(),
                value: def.unit.format(raw),
                min: def.unit.format(low),
                max: def.unit.format(high),
                history: hist.clone(),
            });
            if def.idx == 1 {
                data.info.gpu_clock = def.unit.format(raw);
            } else if def.idx == 2 {
                data.info.memory_clock = def.unit.format(raw);
            }
        }
        data.note = "数据来源：AMD Display Library（ADL2 PMLog）。最小值 / 最大值 / 曲线统计自本次启动以来。".to_string();
        data
    }
}
