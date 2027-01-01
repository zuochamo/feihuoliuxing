use crate::hw::memory;

pub struct SystemInfo {
    pub computer_name: String,
    pub os: String,
    pub architecture: String,
    pub logical_processors: String,
    pub total_memory: String,
    pub runtime: String,
}

pub fn os_pretty_name() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("PRETTY_NAME="))
                .map(|l| l.trim_start_matches("PRETTY_NAME=").trim_matches('"').to_string())
        })
        .unwrap_or_else(|| "Linux".to_string())
}

pub fn collect() -> SystemInfo {
    let computer_name = crate::win::computer_name().unwrap_or_else(|| "未知".to_string());
    let os = os_pretty_name();
    let arch = std::env::consts::ARCH;
    let architecture = match arch {
        "x86_64" => "X64（64 位进程）".to_string(),
        "aarch64" => "ARM64（64 位进程）".to_string(),
        other => format!("{}（{} 位进程）", other, usize::BITS),
    };
    let logical = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let logical_processors = format!("{} 个逻辑处理器", logical);
    let total_memory = memory::total_memory_gb()
        .map(|gb| format!("{:.1} GB", gb))
        .unwrap_or_else(|| "未知".to_string());
    let runtime = "Rust · Linux 原生硬件引擎（sysfs / procfs）".to_string();
    SystemInfo {
        computer_name,
        os,
        architecture,
        logical_processors,
        total_memory,
        runtime,
    }
}
