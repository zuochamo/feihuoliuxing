//! Linux 版 GPU-Z 风格显卡信息采集：基于 DRM sysfs + hwmon + 可选 nvidia-smi。
#![allow(non_snake_case)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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

fn read_trim(p: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(p.as_ref()).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn read_num(p: impl AsRef<Path>) -> Option<f64> {
    read_trim(p).and_then(|s| s.parse::<f64>().ok())
}

fn fmt_bytes(b: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < units.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{} {}", b, units[0])
    } else {
        format!("{:.1} {}", v, units[i])
    }
}

fn pci_ids_path() -> Option<PathBuf> {
    for p in ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids", "/usr/share/pci.ids"] {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    None
}

fn pci_name(vendor_hex: &str, device_hex: &str) -> Option<String> {
    let vid = vendor_hex.trim_start_matches("0x").to_ascii_lowercase();
    let did = device_hex.trim_start_matches("0x").to_ascii_lowercase();
    let text = fs::read_to_string(pci_ids_path()?).ok()?;
    let mut vendor_name = String::new();
    let mut in_vendor = false;
    for line in text.lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if !line.starts_with('\t') {
            if let Some((id, name)) = line.split_once(' ') {
                in_vendor = id.eq_ignore_ascii_case(&vid);
                if in_vendor {
                    vendor_name = name.trim().to_string();
                }
            }
        } else if !line.starts_with("\t\t") && in_vendor {
            if let Some((id, name)) = line.trim_start().split_once(' ') {
                if id.eq_ignore_ascii_case(&did) {
                    return Some(format!("{} {}", vendor_name, name.trim()));
                }
            }
        }
    }
    None
}

fn vendor_display(vendor_hex: &str) -> String {
    match vendor_hex.trim_start_matches("0x") {
        "1002" => "AMD".to_string(),
        "10de" => "NVIDIA".to_string(),
        "8086" => "Intel".to_string(),
        other => other.to_string(),
    }
}

fn nvidia_smi() -> Option<(String, String, String, String, String)> {
    // name, driver_version, memory.total(MiB), temperature, utilization
    let out = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,driver_version,memory.total,temperature.gpu,utilization.gpu",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next()?;
    let parts: Vec<String> = line.split(',').map(|s| s.trim().to_string()).collect();
    if parts.len() < 5 {
        return None;
    }
    Some((parts[0].clone(), parts[1].clone(), parts[2].clone(), parts[3].clone(), parts[4].clone()))
}

pub fn driver_version_for(name: &str, sys: Option<&str>) -> String {
    if let Some(v) = nvidia_smi() {
        if name.to_lowercase().contains("nvidia") || name.to_lowercase().contains("geforce") || name.to_lowercase().contains("quadro") || name.to_lowercase().contains("rtx") {
            return v.1;
        }
    }
    if let Some(v) = sys {
        if let Some(pb) = pci_ids_path() {
            let _ = pb;
        }
        return v.to_string();
    }
    String::new()
}

struct GpuEntry {
    vendor: String,
    device: String,
    name: String,
    dev_dir: PathBuf,
}

fn gpu_entries() -> Vec<GpuEntry> {
    let mut entries = Vec::new();
    let Ok(rd) = fs::read_dir("/sys/class/drm") else {
        return entries;
    };
    let mut cards: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            n.starts_with("card") && !n.contains('-')
        })
        .collect();
    cards.sort();
    let smi = nvidia_smi();
    for card in cards {
        let dev = card.join("device");
        if !dev.exists() {
            continue;
        }
        let vendor = read_trim(dev.join("vendor")).unwrap_or_default();
        let device = read_trim(dev.join("device")).unwrap_or_default();
        let class = read_trim(dev.join("class")).unwrap_or_default();
        if class.starts_with("0x06") || vendor == "0x1a03" {
            // 桥设备或 AST 远程显示，跳过
        }
        // 跳过纯虚拟显示设备（如 QEMU bochs/qxl/virtio）
        if matches!(vendor.as_str(), "0x1234" | "0x1b36" | "0x1af4" | "0x1a03") {
            continue;
        }
        let mut name = pci_name(&vendor, &device).unwrap_or_else(|| {
            format!("{} GPU {}", vendor_display(&vendor), device.trim_start_matches("0x"))
        });
        if vendor == "0x10de" {
            if let Some(s) = &smi {
                name = s.0.clone();
            }
        }
        entries.push(GpuEntry { vendor, device, name, dev_dir: dev });
    }
    entries
}

pub fn all_gpu_names() -> Vec<String> {
    gpu_entries().into_iter().map(|e| e.name).collect()
}

fn static_for(entry: &GpuEntry) -> GpuStatic {
    let dev = &entry.dev_dir;
    let name = entry.name.clone();
    let lower = name.to_lowercase();
    let mut g = GpuStatic {
        name: name.clone(),
        device_id: format!("{}:{}", entry.vendor.trim_start_matches("0x"), entry.device.trim_start_matches("0x")),
        subvendor: vendor_display(&entry.vendor),
        ..Default::default()
    };
    // 驱动
    let driver = fs::read_link(dev.join("driver"))
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_default();
    g.driver_provider = driver.clone();
    g.driver_type = if driver.is_empty() { String::new() } else { "内核驱动".to_string() };
    g.driver_version = driver_version_for(&name, None);
    if g.driver_version.is_empty() && !driver.is_empty() {
        g.driver_version = read_trim(format!("/sys/module/{}/version", driver)).unwrap_or_default();
    }
    // 显存 / 时钟
    let vram = read_num(dev.join("mem_info_vram_total")).map(|v| v as u64).or_else(|| {
        nvidia_smi().and_then(|s| s.2.parse::<f64>().ok().map(|mb| (mb * 1024.0 * 1024.0) as u64))
    });
    if let Some(v) = vram {
        g.memory_size = fmt_bytes(v);
    }
    if let Ok(rd) = fs::read_dir(dev.join("hwmon")) {
        for h in rd.flatten() {
            let hp = h.path();
            if let Some(v) = read_num(hp.join("freq1_input")) {
                g.gpu_clock = format!("{:.0} MHz", v / 1_000_000.0);
            }
            if let Some(v) = read_num(hp.join("freq2_input")) {
                g.memory_clock = format!("{:.0} MHz", v / 1_000_000.0);
            }
        }
    }
    if let Some(mem_type) = read_trim(dev.join("mem_info_vram_vendor")) {
        g.memory_type = mem_type;
    }
    if lower.contains("nvidia") || lower.contains("geforce") || lower.contains("rtx") || lower.contains("quadro") {
        g.codename = String::new();
    }
    g
}

pub fn collect_static() -> GpuStatic {
    let entries = gpu_entries();
    match entries.first() {
        Some(e) => static_for(e),
        None => GpuStatic::default(),
    }
}

pub struct GpuCollector {
    base: GpuStatic,
    dev_dir: Option<PathBuf>,
    vendor: String,
    hist: HashMap<String, Vec<f32>>,
}

impl GpuCollector {
    pub fn new(base: GpuStatic) -> Self {
        let entries = gpu_entries();
        let (dev_dir, vendor) = entries
            .first()
            .map(|e| (Some(e.dev_dir.clone()), e.vendor.clone()))
            .unwrap_or((None, String::new()));
        Self {
            base,
            dev_dir,
            vendor,
            hist: HashMap::new(),
        }
    }

    pub fn empty_data() -> GpuzData {
        GpuzData {
            info: GpuStatic::default(),
            sensors: Vec::new(),
            adl_ok: false,
            note: String::new(),
        }
    }

    fn push_sensor(&mut self, out: &mut Vec<GpuSensor>, label: &str, value: f32, display: String) {
        let h = self.hist.entry(label.to_string()).or_default();
        h.push(value);
        if h.len() > 64 {
            h.remove(0);
        }
        let min = h.iter().cloned().fold(f32::INFINITY, f32::min);
        let max = h.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        out.push(GpuSensor {
            label: label.to_string(),
            value: display,
            min: if min.is_finite() { format!("{:.0}", min) } else { String::new() },
            max: if max.is_finite() { format!("{:.0}", max) } else { String::new() },
            history: h.clone(),
        });
    }

    pub fn poll(&mut self) -> GpuzData {
        let mut sensors = Vec::new();
        let info = if self.base.name.is_empty() {
            GpuStatic::default()
        } else {
            self.base.clone()
        };
        let dev_opt = self.dev_dir.clone();
        if let Some(dev) = &dev_opt {
            if let Ok(rd) = fs::read_dir(dev.join("hwmon")) {
                for h in rd.flatten() {
                    let hp = h.path();
                    if let Some(v) = read_num(hp.join("temp1_input")) {
                        let c = (v / 1000.0) as f32;
                        self.push_sensor(&mut sensors, "GPU 温度", c, format!("{:.0} °C", c));
                    }
                    if let Some(v) = read_num(hp.join("power1_average")).or_else(|| read_num(hp.join("power1_input"))) {
                        let w = (v / 1_000_000.0) as f32;
                        self.push_sensor(&mut sensors, "GPU 功耗", w, format!("{:.1} W", w));
                    }
                    if let Some(v) = read_num(hp.join("fan1_input")) {
                        let rpm = v as f32;
                        self.push_sensor(&mut sensors, "风扇转速", rpm, format!("{:.0} RPM", rpm));
                    }
                    if let Some(v) = read_num(hp.join("freq1_input")) {
                        let mhz = (v / 1_000_000.0) as f32;
                        self.push_sensor(&mut sensors, "核心频率", mhz, format!("{:.0} MHz", mhz));
                    }
                    if let Some(v) = read_num(hp.join("freq2_input")) {
                        let mhz = (v / 1_000_000.0) as f32;
                        self.push_sensor(&mut sensors, "显存频率", mhz, format!("{:.0} MHz", mhz));
                    }
                }
            }
            if let Some(v) = read_num(dev.join("gpu_busy_percent")) {
                let p = v as f32;
                self.push_sensor(&mut sensors, "GPU 负载", p, format!("{:.0} %", p));
            }
        }
        // NVIDIA 专有驱动：通过 nvidia-smi 读取
        if self.vendor == "0x10de" {
            if let Some(s) = nvidia_smi() {
                if let Ok(t) = s.3.parse::<f32>() {
                    if !sensors.iter().any(|x| x.label.contains("温度")) {
                        self.push_sensor(&mut sensors, "GPU 温度", t, format!("{:.0} °C", t));
                    }
                }
                if let Ok(u) = s.4.parse::<f32>() {
                    if !sensors.iter().any(|x| x.label.contains("负载")) {
                        self.push_sensor(&mut sensors, "GPU 负载", u, format!("{:.0} %", u));
                    }
                }
            }
        }
        let mut data = self.base.clone();
        data.driver_version = info.driver_version;
        GpuzData {
            info: data,
            sensors,
            adl_ok: false,
            note: if self.dev_dir.is_none() { "未检测到独立显卡".to_string() } else { String::new() },
        }
    }
}