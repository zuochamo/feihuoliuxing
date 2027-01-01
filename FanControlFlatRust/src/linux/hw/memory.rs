use crate::hw::{SensorDump, SType};
use crate::model::fmt_0_1;

pub const HW_ID: &str = "/ram";
pub const HW_NAME: &str = "Generic Memory";
pub const HW_GROUP: &str = "内存";
pub const HW_TYPE: &str = "内存";

fn meminfo() -> (u64, u64, u64) {
    // (total, available, free) 单位 kB
    let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let get = |key: &str| -> u64 {
        text.lines()
            .find(|l| l.starts_with(key) && l[key.len()..].starts_with(':'))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
    };
    (get("MemTotal"), get("MemAvailable"), get("MemFree"))
}

pub fn total_memory_gb() -> Option<f64> {
    let (total, _, _) = meminfo();
    if total == 0 {
        None
    } else {
        Some(total as f64 / 1024.0 / 1024.0)
    }
}

pub fn read() -> Vec<SensorDump> {
    let (total_kb, avail_kb, free_kb) = meminfo();
    if total_kb == 0 {
        return Vec::new();
    }
    let total_gb = total_kb as f64 / 1024.0 / 1024.0;
    let used_kb = total_kb.saturating_sub(avail_kb);
    let used_gb = used_kb as f64 / 1024.0 / 1024.0;
    let avail_gb = avail_kb as f64 / 1024.0 / 1024.0;
    let free_gb = free_kb as f64 / 1024.0 / 1024.0;
    let pct = used_kb as f32 / total_kb as f32 * 100.0;
    vec![
        SensorDump { stype: SType::Load, name: "内存占用率".to_string(), display: format!("{} %", fmt_0_1(pct)) },
        SensorDump { stype: SType::Data, name: "总容量".to_string(), display: format!("{:.1} GB", total_gb) },
        SensorDump { stype: SType::Data, name: "已使用".to_string(), display: format!("{:.1} GB", used_gb) },
        SensorDump { stype: SType::Data, name: "可用".to_string(), display: format!("{:.1} GB", avail_gb) },
        SensorDump { stype: SType::Data, name: "空闲".to_string(), display: format!("{:.1} GB", free_gb) },
    ]
}
