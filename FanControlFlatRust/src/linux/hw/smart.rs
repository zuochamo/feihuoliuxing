//! Linux 版存储设备信息：基于 /sys/block、/sys/class/nvme 与可选 smartctl。
#![allow(non_snake_case, dead_code)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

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

pub fn fmt_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{} {}", bytes, UNITS[0])
    } else if v >= 100.0 {
        format!("{:.0} {}", v, UNITS[i])
    } else if v >= 10.0 {
        format!("{:.1} {}", v, UNITS[i])
    } else {
        format!("{:.2} {}", v, UNITS[i])
    }
}

fn read_trim(p: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(p.as_ref()).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn read_num(p: impl AsRef<Path>) -> Option<f64> {
    read_trim(p).and_then(|s| s.parse::<f64>().ok())
}

fn mounts_by_dev() -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    if let Ok(text) = fs::read_to_string("/proc/mounts") {
        for line in text.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 2 {
                let dev = parts[0].trim_start_matches("/dev/").to_string();
                map.entry(dev).or_default().push(parts[1].to_string());
            }
        }
    }
    map
}

fn nvme_temp(dev: &str) -> Option<f32> {
    // /sys/block/nvme0n1/device 指向 nvme 控制器目录，其下 hwmon 提供温度
    let base = PathBuf::from("/sys/block").join(dev).join("device");
    if let Ok(rd) = fs::read_dir(base.join("hwmon")) {
        for h in rd.flatten() {
            if let Some(v) = read_num(h.path().join("temp1_input")) {
                return Some((v / 1000.0) as f32);
            }
        }
    }
    let base2 = PathBuf::from("/sys/class/nvme");
    if let Ok(rd) = fs::read_dir(base2) {
        for e in rd.flatten() {
            if let Ok(rd2) = fs::read_dir(e.path().join("hwmon")) {
                for h in rd2.flatten() {
                    if let Some(v) = read_num(h.path().join("temp1_input")) {
                        return Some((v / 1000.0) as f32);
                    }
                }
            }
        }
    }
    None
}

fn smartctl_attrs(dev: &str) -> (Option<f32>, Option<f32>, Option<Health>, Vec<SmartAttr>) {
    let out = std::process::Command::new("smartctl").args(["-H", "-A", &format!("/dev/{}", dev)]).output();
    let Ok(out) = out else {
        return (None, None, None, Vec::new());
    };
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let mut health = None;
    let mut temp = None;
    let mut life = None;
    let mut attrs = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if l.contains("PASSED") && l.contains("result") {
            health = Some(Health::Good);
        } else if l.contains("FAILED") && l.contains("result") {
            health = Some(Health::Bad);
        } else if l.starts_with("Temperature:") || l.starts_with("Current Drive Temperature:") {
            if let Some(v) = l.split_whitespace().find_map(|t| t.parse::<f32>().ok()) {
                temp = Some(v);
            }
        } else if l.contains("Percentage Used:") {
            if let Some(v) = l.split_whitespace().find_map(|t| t.trim_end_matches('%').parse::<f32>().ok()) {
                life = Some((100.0 - v).max(0.0));
            }
        } else {
            let cols: Vec<&str> = l.split_whitespace().collect();
            if cols.len() >= 10 && cols[0].chars().all(|c| c.is_ascii_hexdigit()) && cols[0].len() <= 3 {
                if let Ok(id) = u8::from_str_radix(cols[0].trim_start_matches('0'), 16) {
                    let value = cols[3].parse::<u8>().unwrap_or(0);
                    let worst = cols[4].parse::<u8>().unwrap_or(0);
                    let thr = cols[5].parse::<u8>().unwrap_or(0);
                    let raw = cols[9..].join(" ");
                    attrs.push(SmartAttr {
                        id,
                        name: cols[1].to_string(),
                        value,
                        worst,
                        threshold: thr,
                        raw,
                    });
                }
            }
        }
    }
    (temp, life, health, attrs)
}

pub fn collect() -> Vec<DiskInfo> {
    let mut out = Vec::new();
    let mounts = mounts_by_dev();
    let Ok(rd) = fs::read_dir("/sys/block") else {
        return out;
    };
    let mut names: Vec<String> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| {
            !(n.starts_with("loop") || n.starts_with("ram") || n.starts_with("zram") || n.starts_with("dm-") || n.starts_with("sr") || n.starts_with("md"))
        })
        .collect();
    names.sort();
    let mut index = 0u32;
    for name in names {
        let base = PathBuf::from("/sys/block").join(&name);
        let dev_dir = base.join("device");
        let model = read_trim(dev_dir.join("model"))
            .or_else(|| read_trim(dev_dir.join("name")))
            .unwrap_or_else(|| name.clone());
        let serial = read_trim(dev_dir.join("serial"))
            .or_else(|| read_trim(dev_dir.join("wwid")))
            .unwrap_or_default();
        let firmware = read_trim(dev_dir.join("firmware_rev"))
            .or_else(|| read_trim(dev_dir.join("rev")))
            .unwrap_or_default();
        let sectors: u64 = read_trim(base.join("size")).and_then(|s| s.parse().ok()).unwrap_or(0);
        let size_bytes = sectors * 512;
        let rotational = read_trim(base.join("queue/rotational")).unwrap_or_default();
        let is_nvme = name.starts_with("nvme");
        let is_virt = name.starts_with("vd") || name.starts_with("xvd");
        let bus = if is_nvme {
            "NVMe".to_string()
        } else if name.starts_with("pmem") {
            "持久内存 (PMEM)".to_string()
        } else if name.starts_with("mmcblk") {
            "eMMC / SD".to_string()
        } else if is_virt {
            "虚拟磁盘".to_string()
        } else if rotational == "0" {
            "SATA (SSD)".to_string()
        } else {
            "SATA".to_string()
        };
        let media = if is_nvme {
            "固态硬盘".to_string()
        } else if rotational == "0" || is_virt {
            "固态硬盘".to_string()
        } else {
            "机械硬盘".to_string()
        };
        let mut letters = mounts.get(&name).cloned().unwrap_or_default();
        if letters.is_empty() {
            // 分区挂载点
            if let Ok(rd) = fs::read_dir(&base) {
                for e in rd.flatten() {
                    let pn = e.file_name().to_string_lossy().to_string();
                    if pn.starts_with(&name) && pn != name {
                        if let Some(m) = mounts.get(&pn) {
                            letters.extend(m.clone());
                        }
                    }
                }
            }
        }
        let mounted = letters.join(" ");
        let temperature = if is_nvme { nvme_temp(&name) } else { None };
        let (s_temp, life, health, attrs) = smartctl_attrs(&name);
        let mut details = vec![("设备节点".to_string(), format!("/dev/{}", name))];
        if !mounted.is_empty() {
            details.push(("挂载点".to_string(), mounted.clone()));
        }
        if let Some(t) = temperature.or(s_temp) {
            details.push(("温度".to_string(), format!("{:.0} °C", t)));
        }
        out.push(DiskInfo {
            index,
            model,
            serial,
            firmware,
            bus,
            size_bytes,
            letters: mounted,
            media,
            health: health.unwrap_or(Health::Unknown),
            temperature: temperature.or(s_temp),
            life_percent: life,
            details,
            smart: attrs,
            note: if health.is_none() {
                Some("安装 smartmontools 后可用 smartctl 读取更完整的健康信息".to_string())
            } else {
                None
            },
        });
        index += 1;
    }
    out
}
