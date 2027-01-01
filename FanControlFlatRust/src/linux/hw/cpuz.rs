//! Linux 版 CPU-Z 风格硬件参数采集：/proc/cpuinfo + sysfs + DMI。
#![allow(non_snake_case)]

use crate::model::LiveCpu;

#[derive(Clone, Default)]
pub struct CpuzData {
    pub cpu: CpuInfo,
    pub mainboard: MainboardInfo,
    pub memory: MemoryInfo,
    pub spd: Vec<SpdInfo>,
    pub graphics: GraphicsInfo,
}

#[derive(Clone, Default)]
pub struct CpuInfo {
    pub name: String,
    pub codename: String,
    pub tdp: String,
    pub socket: String,
    pub spec: String,
    pub family: String,
    pub model: String,
    pub stepping: String,
    pub ext_family: String,
    pub ext_model: String,
    pub instructions: String,
    pub cores: usize,
    pub threads: usize,
    pub l1_data: String,
    pub l1_inst: String,
    pub l2: String,
    pub l3: String,
}

#[derive(Clone, Default)]
pub struct MainboardInfo {
    pub manufacturer: String,
    pub product: String,
    pub chipset: String,
    pub lpcio: String,
    pub bios_brand: String,
    pub bios_version: String,
    pub bios_date: String,
    pub bios_type: String,
}

#[derive(Clone, Default)]
pub struct MemoryInfo {
    pub kind: String,
    pub total: String,
    pub channels: String,
    pub dram_freq: String,
    pub timings: String,
    pub slots: String,
}

#[derive(Clone, Default)]
pub struct SpdInfo {
    pub slot: String,
    pub populated: bool,
    pub module_size: String,
    pub kind: String,
    pub max_bandwidth: String,
    pub manufacturer: String,
    pub part_number: String,
    pub serial: String,
    pub prod_date: String,
    pub ranks: String,
    pub timings: String,
    pub voltage: String,
}

#[derive(Clone, Default)]
pub struct GraphicsInfo {
    pub name: String,
    pub manufacturer: String,
    pub driver_version: String,
    pub driver_date: String,
    pub vram: String,
    pub others: Vec<String>,
}

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn cpuinfo_field(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        if line.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim() == key {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

fn fmt_cache_kb(bytes_txt: &str) -> String {
    // sysfs 里为 "32K" / "512K" / "8192K" 等
    let t = bytes_txt.trim();
    let (num, unit) = match t.chars().last() {
        Some(c) if c.is_alphabetic() => (t.trim_end_matches(c), c.to_ascii_uppercase()),
        _ => (t, 'K'),
    };
    if let Ok(v) = num.parse::<u64>() {
        match unit {
            'K' => format!("{} KB", v),
            'M' => format!("{} MB", v),
            'G' => format!("{} GB", v),
            _ => format!("{} {}", v, unit),
        }
    } else {
        t.to_string()
    }
}

fn cache_info() -> (String, String, String, String) {
    let mut l1d = String::new();
    let mut l1i = String::new();
    let mut l2 = String::new();
    let mut l3 = String::new();
    for i in 0..8 {
        let base = format!("/sys/devices/system/cpu/cpu0/cache/index{}", i);
        let level = read(&format!("{}/level", base));
        let ty = read(&format!("{}/type", base));
        let size = read(&format!("{}/size", base));
        let (Some(level), Some(ty), Some(size)) = (level, ty, size) else {
            continue;
        };
        let disp = fmt_cache_kb(&size);
        match (level.as_str(), ty.as_str()) {
            ("1", "Data") => l1d = disp,
            ("1", "Instruction") => l1i = disp,
            ("2", _) => l2 = disp,
            ("3", _) => l3 = disp,
            _ => {}
        }
    }
    (l1d, l1i, l2, l3)
}

fn instructions_from_flags(flags: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for f in flags.split_whitespace() {
        let up = f.to_ascii_uppercase();
        if matches!(
            up.as_str(),
            "MMX" | "SSE" | "SSE2" | "SSE3" | "SSSE3" | "SSE4_1" | "SSE4_2" | "AVX" | "AVX2"
                | "AVX512F" | "AVX512DQ" | "AVX512IFMA" | "AVX512PF" | "AVX512ER" | "AVX512CD"
                | "AVX512BW" | "AVX512VL" | "AES" | "FMA" | "F16C" | "BMI1" | "BMI2" | "SHA_NI"
                | "ADX" | "CLMUL" | "POPCNT" | "RDRAND" | "RDSEED" | "MOVBE" | "ABM" | "SVM" | "VMX"
                | "3DNOW" | "3DNOWEXT"
        ) {
            let pretty = up.replace("_NI", "&").replace('_', ".");
            if !out.contains(&pretty) {
                out.push(pretty);
            }
        }
    }
    out.join(", ")
}

fn cores_from_topology(text: &str) -> (usize, usize, usize) {
    let threads = text.lines().filter(|l| l.starts_with("processor")).count().max(1);
    let mut phys_ids: Vec<String> = text
        .lines()
        .filter(|l| l.starts_with("physical id"))
        .filter_map(|l| l.split_once(':').map(|(_, v)| v.trim().to_string()))
        .collect();
    phys_ids.sort();
    phys_ids.dedup();
    let sockets = phys_ids.len().max(1);
    let cores = cpuinfo_field(text, "cpu cores")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or_else(|| (threads / sockets).max(1));
    (cores.max(1), threads, sockets)
}

fn cpu_info() -> CpuInfo {
    let text = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let name = cpuinfo_field(&text, "model name").unwrap_or_else(|| "Unknown CPU".to_string());
    let vendor = cpuinfo_field(&text, "vendor_id").unwrap_or_default();
    let (cores, threads, sockets) = cores_from_topology(&text);
    let (l1d, l1i, l2, l3) = cache_info();
    let flags = cpuinfo_field(&text, "flags").unwrap_or_default();
    let socket = read("/sys/class/dmi/id/processor_version")
        .filter(|_| false)
        .unwrap_or_else(|| {
            if sockets > 1 {
                format!("{} x Socket", sockets)
            } else {
                "Socket".to_string()
            }
        });
    CpuInfo {
        name: name.clone(),
        codename: String::new(),
        tdp: String::new(),
        socket,
        spec: if vendor.is_empty() { name } else { vendor },
        family: cpuinfo_field(&text, "cpu family").unwrap_or_default(),
        model: cpuinfo_field(&text, "model").unwrap_or_default(),
        stepping: cpuinfo_field(&text, "stepping").unwrap_or_default(),
        ext_family: cpuinfo_field(&text, "cpu family").unwrap_or_default(),
        ext_model: cpuinfo_field(&text, "model").unwrap_or_default(),
        instructions: instructions_from_flags(&flags),
        cores,
        threads,
        l1_data: l1d,
        l1_inst: l1i,
        l2,
        l3,
    }
}

fn mainboard_info() -> MainboardInfo {
    MainboardInfo {
        manufacturer: read("/sys/class/dmi/id/board_vendor")
            .or_else(|| read("/sys/class/dmi/id/sys_vendor"))
            .unwrap_or_default(),
        product: read("/sys/class/dmi/id/board_name")
            .or_else(|| read("/sys/class/dmi/id/product_name"))
            .unwrap_or_default(),
        chipset: String::new(),
        lpcio: String::new(),
        bios_brand: read("/sys/class/dmi/id/bios_vendor").unwrap_or_default(),
        bios_version: read("/sys/class/dmi/id/bios_version").unwrap_or_default(),
        bios_date: read("/sys/class/dmi/id/bios_date").unwrap_or_default(),
        bios_type: read("/sys/class/dmi/id/bios_type").unwrap_or_else(|| "BIOS".to_string()),
    }
}

fn meminfo_value(text: &str, key: &str) -> Option<u64> {
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(key) {
            if rest.starts_with(':') {
                return rest[1..].split_whitespace().next().and_then(|v| v.parse::<u64>().ok());
            }
        }
    }
    None
}

fn fmt_kb(kb: u64) -> String {
    if kb >= 1024 * 1024 {
        format!("{:.1} GB", kb as f64 / 1024.0 / 1024.0)
    } else {
        format!("{} MB", kb / 1024)
    }
}

fn memory_info() -> MemoryInfo {
    let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let total = meminfo_value(&text, "MemTotal").unwrap_or(0);
    MemoryInfo {
        kind: String::new(),
        total: if total > 0 { fmt_kb(total) } else { String::new() },
        channels: String::new(),
        dram_freq: String::new(),
        timings: String::new(),
        slots: String::new(),
    }
}

fn graphics_info() -> GraphicsInfo {
    let g = crate::hw::gpuz::collect_static();
    let mut others = Vec::new();
    for gpu in crate::hw::gpuz::all_gpu_names() {
        if gpu != g.name && !gpu.is_empty() {
            others.push(gpu);
        }
    }
    GraphicsInfo {
        name: g.name,
        manufacturer: g.subvendor,
        driver_version: g.driver_version,
        driver_date: g.driver_date,
        vram: g.memory_size,
        others,
    }
}

pub fn collect() -> CpuzData {
    CpuzData {
        cpu: cpu_info(),
        mainboard: mainboard_info(),
        memory: memory_info(),
        spd: Vec::new(),
        graphics: graphics_info(),
    }
}

pub fn poll_live(_bus_mhz: Option<f32>) -> LiveCpu {
    LiveCpu {
        core_speed_mhz: None,
        multiplier: None,
        bus_mhz: _bus_mhz,
        voltage: None,
    }
}