use crate::hw::memory;
use crate::win::{computer_name, os_version};

pub struct SystemInfo {
    pub computer_name: String,
    pub os: String,
    pub architecture: String,
    pub logical_processors: String,
    pub total_memory: String,
    pub runtime: String,
}

pub fn collect() -> SystemInfo {
    let computer_name = computer_name().unwrap_or_else(|| "未知".to_string());
    let (major, minor, build) = os_version();
    let os = format!("Microsoft Windows {}.{}.{}", major, minor, build);
    let architecture = format!("X64（64 位进程）");
    let logical = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let logical_processors = format!("{} 个逻辑处理器", logical);
    let total_memory = memory::total_memory_gb()
        .map(|gb| format!("{:.1} GB", gb))
        .unwrap_or_else(|| "未知".to_string());
    let runtime = "Rust · 纯 Rust 硬件引擎（无 .NET）".to_string();
    SystemInfo {
        computer_name,
        os,
        architecture,
        logical_processors,
        total_memory,
        runtime,
    }
}
