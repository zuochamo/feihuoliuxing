//! Linux 版硬件监控引擎：基于 sysfs / procfs 读取温度、转速、负载、频率等信息。
pub mod cpuz;
pub mod gpuz;
pub mod memory;
pub mod smart;

use crate::model::*;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SType {
    Temperature,
    Fan,
    Control,
    Load,
    Power,
    Clock,
    Voltage,
    Data,
    Level,
}

#[derive(Clone, Debug)]
pub struct SensorDump {
    pub stype: SType,
    pub name: String,
    pub display: String,
}

pub enum Cmd {
    Configs(Vec<FanConfig>),
    Interval(u32),
    Shutdown,
}

pub struct HardwareHandle {
    pub cmd_tx: Sender<Cmd>,
    pub snap_rx: Receiver<Snapshot>,
    pub init_rx: Receiver<InitStatus>,
    pub cpuz_rx: Receiver<cpuz::CpuzData>,
    pub gpuz_rx: Receiver<gpuz::GpuzData>,
    pub disk_rx: Receiver<Vec<smart::DiskInfo>>,
    join: Option<JoinHandle<()>>,
}

impl HardwareHandle {
    pub fn send_configs(&self, configs: &[FanConfig]) {
        let _ = self.cmd_tx.send(Cmd::Configs(configs.to_vec()));
    }
    pub fn set_interval(&self, ms: u32) {
        let _ = self.cmd_tx.send(Cmd::Interval(ms));
    }
    pub fn shutdown(&mut self) {
        let _ = self.cmd_tx.send(Cmd::Shutdown);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for HardwareHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn spawn(refresh_ms: u32, configs: Vec<FanConfig>) -> HardwareHandle {
    let (cmd_tx, cmd_rx) = mpsc::channel::<Cmd>();
    let (snap_tx, snap_rx) = mpsc::sync_channel::<Snapshot>(2);
    let (init_tx, init_rx) = mpsc::channel::<InitStatus>();
    let (cpuz_tx, cpuz_rx) = mpsc::channel::<cpuz::CpuzData>();
    let (gpuz_tx, gpuz_rx) = mpsc::sync_channel::<gpuz::GpuzData>(2);
    let (disk_tx, disk_rx) = mpsc::sync_channel::<Vec<smart::DiskInfo>>(2);

    let join = std::thread::Builder::new()
        .name("hardware".to_string())
        .spawn(move || {
            run_hardware_thread(
                refresh_ms, configs, cmd_rx, snap_tx, init_tx, cpuz_tx, gpuz_tx, disk_tx,
            );
        })
        .ok();

    HardwareHandle {
        cmd_tx,
        snap_rx,
        init_rx,
        cpuz_rx,
        gpuz_rx,
        disk_rx,
        join,
    }
}

fn read_trim(path: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(path.as_ref()).ok().map(|s| s.trim().to_string())
}

fn read_num(path: impl AsRef<Path>) -> Option<f64> {
    read_trim(path).and_then(|s| s.parse::<f64>().ok())
}

#[derive(Clone, Copy, Default)]
struct CpuTicks {
    total: u64,
    idle: u64,
}

fn cpu_ticks() -> CpuTicks {
    if let Ok(text) = fs::read_to_string("/proc/stat") {
        if let Some(line) = text.lines().next() {
            if line.starts_with("cpu") {
                let vals: Vec<u64> = line
                    .split_whitespace()
                    .skip(1)
                    .filter_map(|v| v.parse::<u64>().ok())
                    .collect();
                if vals.len() >= 4 {
                    let idle = vals[3] + vals.get(4).copied().unwrap_or(0);
                    let total = vals.iter().sum();
                    return CpuTicks { total, idle };
                }
            }
        }
    }
    CpuTicks::default()
}

struct CpuState {
    last: CpuTicks,
    load_pct: f32,
}

impl CpuState {
    fn new() -> Self {
        Self {
            last: cpu_ticks(),
            load_pct: 0.0,
        }
    }
    fn update(&mut self) -> f32 {
        let cur = cpu_ticks();
        let dt = cur.total.saturating_sub(self.last.total);
        let di = cur.idle.saturating_sub(self.last.idle);
        if dt > 0 {
            self.load_pct = ((dt.saturating_sub(di)) as f32 / dt as f32) * 100.0;
        }
        self.last = cur;
        self.load_pct
    }
}

fn cpu_name() -> String {
    if let Ok(text) = fs::read_to_string("/proc/cpuinfo") {
        for line in text.lines() {
            if let Some(v) = line.strip_prefix("model name") {
                if let Some((_, val)) = v.split_once(':') {
                    let name = val.trim();
                    if !name.is_empty() {
                        return name.to_string();
                    }
                }
            }
        }
    }
    "Generic CPU".to_string()
}

fn cpu_freq_mhz() -> Option<f32> {
    if let Ok(text) = fs::read_to_string("/proc/cpuinfo") {
        for line in text.lines() {
            if let Some(v) = line.strip_prefix("cpu MHz") {
                if let Some((_, val)) = v.split_once(':') {
                    if let Ok(f) = val.trim().parse::<f32>() {
                        return Some(f);
                    }
                }
            }
        }
    }
    None
}

struct HwmonChip {
    hwmon: PathBuf,
    chips: String,
    name: String,
}

fn hwmon_chips() -> Vec<HwmonChip> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir("/sys/class/hwmon") else {
        return out;
    };
    for e in rd.flatten() {
        let hwmon = e.path();
        let name = read_trim(hwmon.join("name")).unwrap_or_default();
        let chips = fs::read_link(hwmon.join("device")).ok().and_then(|p| {
            p.file_name().map(|n| n.to_string_lossy().to_string())
        }).unwrap_or_default();
        out.push(HwmonChip { hwmon, name, chips });
    }
    out
}

fn cpu_chip(name: &str) -> bool {
    matches!(name, "coretemp" | "k10temp" | "zenpower" | "cpu_thermal" | "soc_thermal")
}

fn board_chip(name: &str) -> bool {
    name.starts_with("nct6") || name.starts_with("nct67") || name.starts_with("f718") || name.starts_with("it8")
        || name.starts_with("asus") || name.starts_with("w83") || name.starts_with("f71")
}

struct GpuRead {
    temps: Vec<(String, f32)>,
    fans: Vec<(String, f32)>,
    load: Option<f32>,
    power: Option<f32>,
    temp: Option<f32>,
}

fn collect_gpu_read() -> Option<GpuRead> {
    let drm = fs::read_dir("/sys/class/drm").ok()?;
    let mut cards: Vec<PathBuf> = drm
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            n.starts_with("card") && !n.contains('-')
        })
        .collect();
    cards.sort();
    for card in cards {
        let dev = card.join("device");
        if !dev.exists() {
            continue;
        }
        let vendor = read_trim(dev.join("vendor")).unwrap_or_default();
        let mut temps = Vec::new();
        let mut fans = Vec::new();
        if let Ok(rd) = fs::read_dir(dev.join("hwmon")) {
            for h in rd.flatten() {
                let hp = h.path();
                for entry in fs::read_dir(&hp).into_iter().flatten().flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    let p = entry.path();
                    if name.starts_with("temp") && name.ends_with("_input") {
                        if let Some(v) = read_num(&p) {
                            temps.push((format!("温度 {} {}", vendor, name), (v / 1000.0) as f32));
                        }
                    } else if name.starts_with("fan") && name.ends_with("_input") {
                        if let Some(v) = read_num(&p) {
                            fans.push((format!("风扇 {}", name), v as f32));
                        }
                    }
                }
            }
        }
        // 部分 AMD 显卡温度只在设备目录下暴露。
        if temps.is_empty() {
            if let Ok(rd) = fs::read_dir(&dev) {
                for e in rd.flatten() {
                    let name = e.file_name().to_string_lossy().to_string();
                    if name.starts_with("temp") && name.ends_with("_input") {
                        if let Some(v) = read_num(e.path()) {
                            temps.push((format!("温度 {}", name), (v / 1000.0) as f32));
                        }
                    }
                }
            }
        }
        let load = read_num(dev.join("gpu_busy_percent")).map(|v| v as f32);
        let power = ["power1_average", "power1_input"]
            .iter()
            .find_map(|f| read_num(dev.join(f)))
            .map(|v| (v / 1_000_000.0) as f32);
        let temp = temps.first().map(|(_, v)| *v);
        if temp.is_some() || load.is_some() || vendor == "0x10de" {
            return Some(GpuRead {
                temps,
                fans,
                load,
                power,
                temp,
            });
        }
    }
    None
}

fn build_device(
    id: &str,
    group: &str,
    name: &str,
    type_text: &str,
    dump: &[SensorDump],
) -> DeviceInfo {
    let categories: [(SType, &str); 8] = [
        (SType::Temperature, "温度"),
        (SType::Fan, "转速"),
        (SType::Control, "控制"),
        (SType::Load, "负载"),
        (SType::Power, "功率"),
        (SType::Clock, "频率"),
        (SType::Voltage, "电压"),
        (SType::Data, "数据"),
    ];
    let mut summary = Vec::new();
    for (st, label) in categories {
        let count = dump.iter().filter(|d| d.stype == st).count();
        if count > 0 {
            summary.push((label.to_string(), count));
        }
    }
    let mut candidates: Vec<&SensorDump> = dump
        .iter()
        .filter(|d| {
            matches!(d.stype, SType::Temperature | SType::Fan | SType::Control | SType::Power | SType::Load)
        })
        .collect();
    candidates.sort_by_key(|d| key_priority(d.stype));
    let key_readings: Vec<(String, String)> = candidates
        .iter()
        .take(5)
        .map(|d| (d.name.clone(), d.display.clone()))
        .collect();
    let extra_count = candidates.len().saturating_sub(5);
    DeviceInfo {
        id: id.to_string(),
        group: group.to_string(),
        name: name.to_string(),
        type_text: type_text.to_string(),
        identifier: id.to_string(),
        summary,
        key_readings,
        extra_count,
    }
}

fn key_priority(t: SType) -> u8 {
    match t {
        SType::Temperature => 0,
        SType::Fan => 1,
        SType::Control => 2,
        SType::Power => 3,
        SType::Load => 4,
        _ => 5,
    }
}

pub fn group_priority(group: &str) -> u8 {
    match group {
        "CPU" => 0,
        "GPU" => 1,
        "主板" => 2,
        "存储" => 3,
        "内存" => 4,
        _ => 5,
    }
}

struct Engine {
    cpu: CpuState,
    cpu_name: String,
    board_name: String,
    gpu: Option<gpuz::GpuCollector>,
    last_disk: Vec<smart::DiskInfo>,
    last_disk_at: Option<Instant>,
    configs: HashMap<String, FanConfig>,
}

fn poll_once(engine: &mut Engine) -> Snapshot {
    let sw = Instant::now();
    let mut temps: Vec<Reading> = Vec::new();
    let mut fans: Vec<Reading> = Vec::new();
    let mut devices: Vec<DeviceInfo> = Vec::new();
    let control_list: Vec<ControlReading> = Vec::new();

    // ---- CPU ----
    let load = engine.cpu.update();
    let freq = cpu_freq_mhz();
    let mut cpu_dump: Vec<SensorDump> = Vec::new();
    let mut cpu_index = 0;
    for chip in hwmon_chips() {
        if !cpu_chip(&chip.name) {
            continue;
        }
        if let Ok(rd) = fs::read_dir(&chip.hwmon) {
            let mut files: Vec<_> = rd.flatten().map(|e| e.path()).collect();
            files.sort();
            for p in files {
                let fname = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if fname.starts_with("temp") && fname.ends_with("_input") {
                    if let Some(v) = read_num(&p) {
                        let base = fname.trim_end_matches("_input");
                        let label = read_trim(chip.hwmon.join(format!("{}_label", base)))
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| format!("温度{}", cpu_index + 1));
                        let c = v / 1000.0;
                        let id = format!("/cpu/temp/{}", cpu_index);
                        cpu_index += 1;
                        cpu_dump.push(SensorDump {
                            stype: SType::Temperature,
                            name: label.clone(),
                            display: format!("{:.1} °C", c),
                        });
                        temps.push(Reading {
                            id,
                            name: label,
                            hardware_name: engine.cpu_name.clone(),
                            group: "CPU".to_string(),
                            value: Some(c as f32),
                        });
                    }
                }
            }
        }
    }
    if let Some(f) = freq {
        cpu_dump.push(SensorDump {
            stype: SType::Clock,
            name: "当前频率".to_string(),
            display: format!("{:.0} MHz", f),
        });
    }
    cpu_dump.push(SensorDump {
        stype: SType::Load,
        name: "总占用率".to_string(),
        display: format!("{:.0} %", load),
    });
    devices.push(build_device("/cpu", "CPU", &engine.cpu_name, "处理器", &cpu_dump));

    // ---- 主板 / Super I/O (nct6775 等 hwmon 驱动) ----
    for chip in hwmon_chips() {
        if !board_chip(&chip.name) {
            continue;
        }
        let mut bdump: Vec<SensorDump> = Vec::new();
        let mut fan_idx = 0;
        if let Ok(rd) = fs::read_dir(&chip.hwmon) {
            let mut files: Vec<_> = rd.flatten().map(|e| e.path()).collect();
            files.sort();
            for p in files {
                let fname = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if fname.starts_with("temp") && fname.ends_with("_input") {
                    if let Some(v) = read_num(&p) {
                        let base = fname.trim_end_matches("_input");
                        let label = read_trim(chip.hwmon.join(format!("{}_label", base)))
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| format!("主板温度{}", bdump.len() + 1));
                        let c = v / 1000.0;
                        let id = format!("/board/temp/{}", bdump.len());
                        bdump.push(SensorDump {
                            stype: SType::Temperature,
                            name: label.clone(),
                            display: format!("{:.1} °C", c),
                        });
                        temps.push(Reading {
                            id,
                            name: label,
                            hardware_name: engine.board_name.clone(),
                            group: "主板".to_string(),
                            value: Some(c as f32),
                        });
                    }
                } else if fname.starts_with("fan") && fname.ends_with("_input") {
                    if let Some(v) = read_num(&p) {
                        let label = read_trim(chip.hwmon.join(format!("{}_label", fname.trim_end_matches("_input"))))
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| format!("风扇{}", fan_idx + 1));
                        let id = format!("/board/fan/{}", fan_idx);
                        fan_idx += 1;
                        bdump.push(SensorDump {
                            stype: SType::Fan,
                            name: label.clone(),
                            display: format!("{:.0} RPM", v),
                        });
                        fans.push(Reading {
                            id,
                            name: label,
                            hardware_name: engine.board_name.clone(),
                            group: "主板".to_string(),
                            value: Some(v as f32),
                        });
                    }
                }
            }
        }
        if !bdump.is_empty() {
            devices.push(build_device(
                &format!("/board/{}", chip.name),
                "主板",
                &engine.board_name,
                "主板传感器",
                &bdump,
            ));
        }
    }

    // ---- 显卡 ----
    if let Some(gc) = engine.gpu.as_mut() {
        let data = gc.poll();
        let mut gdump: Vec<SensorDump> = Vec::new();
        for s in &data.sensors {
            let st = if s.label.contains("温度") {
                SType::Temperature
            } else if s.label.contains("风扇") {
                SType::Fan
            } else if s.label.contains("功耗") {
                SType::Power
            } else if s.label.contains("频率") {
                SType::Clock
            } else {
                SType::Load
            };
            gdump.push(SensorDump { stype: st, name: s.label.clone(), display: s.value.clone() });
        }
        if let Some(s) = data.sensors.iter().find(|s| s.label.contains("温度")) {
            if let Some(v) = s.history.last() {
                temps.push(Reading {
                    id: "/gpu/temp/0".to_string(),
                    name: "GPU 温度".to_string(),
                    hardware_name: data.info.name.clone(),
                    group: "GPU".to_string(),
                    value: Some(*v),
                });
            }
        }
        if !data.info.name.is_empty() {
            devices.push(build_device("/gpu/0", "GPU", &data.info.name, "显卡", &gdump));
        }
    }

    // ---- 存储 ----
    let need_disk = engine.last_disk_at.map(|t| t.elapsed() >= Duration::from_secs(5)).unwrap_or(true);
    if need_disk {
        engine.last_disk = smart::collect();
        engine.last_disk_at = Some(Instant::now());
    }
    let mut disk_dump: Vec<SensorDump> = Vec::new();
    for (i, d) in engine.last_disk.iter().enumerate() {
        disk_dump.push(SensorDump {
            stype: SType::Data,
            name: format!("磁盘{}", i + 1),
            display: format!("{} {}", d.model, smart::fmt_bytes(d.size_bytes)),
        });
    }
    if !disk_dump.is_empty() {
        devices.push(build_device(
            "/disks",
            "存储",
            "存储设备",
            "硬盘 / 固态硬盘",
            &disk_dump,
        ));
        for (i, d) in engine.last_disk.iter().enumerate() {
            if let Some(t) = d.temperature {
                temps.push(Reading {
                    id: format!("/disk/temp/{}", i),
                    name: format!("{} 温度", d.model),
                    hardware_name: d.model.clone(),
                    group: "存储".to_string(),
                    value: Some(t),
                });
            }
        }
    }

    // ---- 内存 ----
    let mem_dump = memory::read();
    if !mem_dump.is_empty() {
        devices.push(build_device(
            memory::HW_ID,
            memory::HW_GROUP,
            memory::HW_NAME,
            memory::HW_TYPE,
            &mem_dump,
        ));
    }

    devices.sort_by_key(|d| group_priority(&d.group));
    let now = crate::win::current_local_time();
    let timestamp = format!("{:02}:{:02}:{:02}", now.hour, now.minute, now.second);
    let update_ms = sw.elapsed().as_secs_f64() * 1000.0;
    Snapshot {
        temps,
        fans,
        controls: control_list,
        devices,
        timestamp,
        update_ms,
        error: None,
        live_cpu: None,
    }
}

fn restore_and_close(_engine: &mut Engine) {}

#[allow(clippy::too_many_arguments)]
fn run_hardware_thread(
    refresh_ms: u32,
    configs: Vec<FanConfig>,
    cmd_rx: Receiver<Cmd>,
    snap_tx: mpsc::SyncSender<Snapshot>,
    init_tx: Sender<InitStatus>,
    cpuz_tx: Sender<cpuz::CpuzData>,
    gpuz_tx: mpsc::SyncSender<gpuz::GpuzData>,
    disk_tx: mpsc::SyncSender<Vec<smart::DiskInfo>>,
) {
    let elevated = crate::win::is_elevated();
    let _ = init_tx.send(InitStatus {
        elevated,
        driver_error: if elevated {
            None
        } else {
            Some("Linux 版部分传感器需要 root 权限（建议用 sudo 运行）".to_string())
        },
        nct_found: false,
    });

    let cpuz_data = cpuz::collect();
    let _ = cpuz_tx.send(cpuz_data);
    let gpu_collector = gpuz::GpuCollector::new(gpuz::collect_static());
    let _ = gpuz_tx.try_send(gpuz::GpuCollector::empty_data());
    let disks = smart::collect();
    let _ = disk_tx.try_send(disks.clone());
    let board_name = read_trim("/sys/class/dmi/id/board_name")
        .filter(|s| !s.is_empty())
        .or_else(|| read_trim("/sys/class/dmi/id/product_name"))
        .unwrap_or_else(|| "主板传感器".to_string());

    let mut engine = Engine {
        cpu: CpuState::new(),
        cpu_name: cpu_name(),
        board_name,
        gpu: Some(gpu_collector),
        last_disk: disks,
        last_disk_at: Some(Instant::now()),
        configs: HashMap::new(),
    };
    for c in configs {
        engine.configs.insert(c.Id.clone(), c);
    }

    let mut interval_ms = refresh_ms.clamp(250, 10000);
    let mut shutdown = false;
    while !shutdown {
        if let Some(gc) = engine.gpu.as_mut() {
            let _ = gpuz_tx.try_send(gc.poll());
        }
        if engine.last_disk_at.map(|t| t.elapsed() >= Duration::from_secs(5)).unwrap_or(true) {
            let list = smart::collect();
            let _ = disk_tx.try_send(list.clone());
            engine.last_disk = list;
            engine.last_disk_at = Some(Instant::now());
        }
        let snapshot = poll_once(&mut engine);
        if let Err(mpsc::TrySendError::Disconnected(_)) = snap_tx.try_send(snapshot) {
            break;
        }
        let deadline = Instant::now() + Duration::from_millis(interval_ms as u64);
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let remaining = deadline - now;
            match cmd_rx.recv_timeout(remaining) {
                Ok(Cmd::Configs(list)) => {
                    engine.configs.clear();
                    for c in list {
                        engine.configs.insert(c.Id.clone(), c);
                    }
                    break;
                }
                Ok(Cmd::Interval(ms)) => {
                    interval_ms = ms.clamp(250, 10000);
                    break;
                }
                Ok(Cmd::Shutdown) => {
                    shutdown = true;
                    break;
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    shutdown = true;
                    break;
                }
            }
        }
    }
    restore_and_close(&mut engine);
}