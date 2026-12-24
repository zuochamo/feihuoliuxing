use crate::hw::{SensorDump, SType};
use crate::model::{fmt_0_1, fmt_0_2};
use crate::win::{GlobalMemoryStatusEx, MemoryStatusEx};

pub const HW_ID: &str = "/ram";
pub const HW_NAME: &str = "Generic Memory";
pub const HW_GROUP: &str = "内存";
pub const HW_TYPE: &str = "内存";

pub fn read() -> Vec<SensorDump> {
    let mut status = MemoryStatusEx::default();
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    if ok == 0 || status.total_phys == 0 {
        return Vec::new();
    }
    let gib = 1024.0 * 1024.0 * 1024.0;
    let phys_used = (status.total_phys - status.avail_phys) as f64 / gib;
    let phys_avail = status.avail_phys as f64 / gib;
    let phys_load = 100.0 - (100.0 * status.avail_phys as f64 / status.total_phys as f64);
    let virt_used = (status.total_page_file.saturating_sub(status.avail_page_file)) as f64 / gib;
    let virt_avail = status.avail_page_file as f64 / gib;
    let virt_load = if status.total_page_file > 0 {
        100.0 - (100.0 * status.avail_page_file as f64 / status.total_page_file as f64)
    } else {
        0.0
    };

    vec![
        SensorDump {
            stype: SType::Data,
            name: "Memory Used".to_string(),
            display: fmt_0_2(phys_used as f32),
        },
        SensorDump {
            stype: SType::Data,
            name: "Memory Available".to_string(),
            display: fmt_0_2(phys_avail as f32),
        },
        SensorDump {
            stype: SType::Load,
            name: "Memory".to_string(),
            display: format!("{} %", fmt_0_1(phys_load as f32)),
        },
        SensorDump {
            stype: SType::Data,
            name: "Virtual Memory Used".to_string(),
            display: fmt_0_2(virt_used as f32),
        },
        SensorDump {
            stype: SType::Data,
            name: "Virtual Memory Available".to_string(),
            display: fmt_0_2(virt_avail as f32),
        },
        SensorDump {
            stype: SType::Load,
            name: "Virtual Memory".to_string(),
            display: format!("{} %", fmt_0_1(virt_load as f32)),
        },
    ]
}

pub fn total_memory_gb() -> Option<f64> {
    let mut status = MemoryStatusEx::default();
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    if ok != 0 && status.total_phys > 0 {
        Some(status.total_phys as f64 / (1024.0 * 1024.0 * 1024.0))
    } else {
        None
    }
}
