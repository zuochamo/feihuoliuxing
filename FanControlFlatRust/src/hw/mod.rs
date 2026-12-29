pub mod amd_cpu;
pub mod cpuz;
pub mod gpu;
pub mod gpuz;
pub mod memory;
pub mod nct67xx;
pub mod nvme;
pub mod smart;

use crate::curve;
use crate::model::*;
use crate::ring0::Ring0;
use crate::win::{current_local_time, is_elevated};
use std::collections::HashMap;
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

struct Engine {
    ring0: Option<Ring0>,
    nct: Option<nct67xx::Nct67xx>,
    cpu: Option<amd_cpu::AmdCpu>,
    nvme: Vec<nvme::Nvme>,
    gpu: Option<gpu::Gpu>,
    bus_mhz: Option<f32>,
}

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
    let elevated = is_elevated();
    let mut driver_error = None;
    let mut ring0 = None;
    if elevated {
        match Ring0::open() {
            Ok(r) => ring0 = Some(r),
            Err(e) => driver_error = Some(e),
        }
    }
    let nct = ring0.as_ref().and_then(|r| nct67xx::Nct67xx::detect(r));
    let nct_found = nct.is_some();
    let nct_name = nct.as_ref().map(|n| n.hw_name());
    let cpu = if ring0.is_some() { amd_cpu::AmdCpu::detect() } else { None };
    let nvme = nvme::Nvme::enumerate();
    let gpu_adapters = gpu::detect_adapters();
    let gpu_names: Vec<String> = gpu_adapters.iter().map(|a| a.name.clone()).collect();
    let primary_gpu = gpu_adapters.first().cloned();
    let gpu = primary_gpu.clone().map(gpu::Gpu::from_adapter);

    let _ = init_tx.send(InitStatus {
        elevated,
        driver_error,
        nct_found,
    });

    let bus_mhz = match (&ring0, &cpu) {
        (Some(r), Some(_)) => amd_cpu::estimate_bus_clock(r),
        _ => None,
    };
    let cpuz_data = cpuz::collect(ring0.as_ref(), nct_name, &gpu_names);
    let primary_is_amd_igpu = primary_gpu
        .as_ref()
        .map(|a| a.vendor == 0x1002 && a.integrated)
        .unwrap_or(false);
    let primary_is_amd = primary_gpu
        .as_ref()
        .map(|a| a.vendor == 0x1002)
        .unwrap_or(false);
    let (gpu_codename, gpu_mem_kind) = if primary_is_amd_igpu {
        (cpuz_data.cpu.codename.as_str(), cpuz_data.memory.kind.as_str())
    } else {
        ("", "")
    };
    let gpu_static = gpuz::GpuStatic::collect(
        ring0.as_ref(),
        primary_gpu.as_ref().map(|a| a.name.as_str()),
        gpu_codename,
        gpu_mem_kind,
    );
    let _ = cpuz_tx.send(cpuz_data);
    let mut gpuz_engine = gpuz::GpuCollector::new(gpu_static, primary_is_amd);
    let _ = gpuz_tx.try_send(gpuz_engine.poll());
    let _ = disk_tx.try_send(smart::collect());
    let mut last_disk_refresh = Instant::now();

    let mut engine = Engine {
        ring0,
        nct,
        cpu,
        nvme,
        gpu,
        bus_mhz,
    };

    let mut configs_map: HashMap<String, FanConfig> = HashMap::new();
    for c in configs {
        configs_map.insert(c.Id.clone(), c);
    }
    let mut last_applied: HashMap<String, f32> = HashMap::new();
    let mut interval_ms = refresh_ms.clamp(250, 10000);

    let mut shutdown = false;
    while !shutdown {
        if last_disk_refresh.elapsed() >= Duration::from_secs(5) {
            let _ = disk_tx.try_send(smart::collect());
            last_disk_refresh = Instant::now();
        }
        let snapshot = poll_once(&mut engine, &configs_map, &mut last_applied);
        let _ = gpuz_tx.try_send(gpuz_engine.poll());
        if let Err(mpsc::TrySendError::Disconnected(_)) = snap_tx.try_send(snapshot) {
            break;
        }

        // Wait for interval, handling commands that arrive in between.
        let deadline = Instant::now() + Duration::from_millis(interval_ms as u64);
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let remaining = deadline - now;
            match cmd_rx.recv_timeout(remaining) {
                Ok(Cmd::Configs(list)) => {
                    configs_map.clear();
                    for c in list {
                        configs_map.insert(c.Id.clone(), c);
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

fn restore_and_close(engine: &mut Engine) {
    if let (Some(r), Some(n)) = (&engine.ring0, &mut engine.nct) {
        n.restore_all(r);
    }
    engine.nct = None;
    engine.cpu = None;
    engine.nvme.clear();
    engine.gpu = None;
    engine.ring0 = None;
}

fn poll_once(
    engine: &mut Engine,
    configs: &HashMap<String, FanConfig>,
    last_applied: &mut HashMap<String, f32>,
) -> Snapshot {
    let sw = Instant::now();
    let mut temps: Vec<Reading> = Vec::new();
    let mut fans: Vec<Reading> = Vec::new();
    let mut controls: Vec<ControlReading> = Vec::new();
    let mut devices: Vec<DeviceInfo> = Vec::new();

    // ---- Super I/O (Nuvoton NCT6793D / NCT6798D) ----
    let mut nct_readings: Option<nct67xx::NctReadings> = None;
    if let (Some(r), Some(n)) = (&engine.ring0, &engine.nct) {
        let nr = n.update(r);
        nct_readings = Some(nr);
    }

    // ---- CPU ----
    let mut cpu_device: Option<DeviceInfo> = None;
    let mut cpu_temps: Vec<Reading> = Vec::new();
    if let Some(cpu) = engine.cpu.as_mut() {
        let name = cpu.name().to_string();
        let (ctemps, cdump) = if let Some(r) = &engine.ring0 {
            cpu.update(r)
        } else {
            (Vec::new(), Vec::new())
        };
        cpu_temps = ctemps;
        cpu_device = Some(build_device(
            amd_cpu::HW_ID,
            amd_cpu::HW_GROUP,
            &name,
            amd_cpu::HW_TYPE,
            &cdump,
        ));
    }
    temps.extend(cpu_temps);
    if let Some(d) = cpu_device {
        devices.push(d);
    }

    // ---- NVMe ----
    // 必须先于风扇控制收集，否则 SSD 温度无法作为曲线温度源。
    for disk in engine.nvme.iter_mut() {
        let (dtemps, ddump) = disk.update();
        temps.extend(dtemps);
        devices.push(build_device(
            &disk.hw_id(),
            nvme::HW_GROUP,
            &disk.model,
            nvme::HW_TYPE,
            &ddump,
        ));
    }

    // ---- NCT readings + fan control application ----
    if let Some(nr) = nct_readings {
        temps.extend(nr.temps.clone());
        fans.extend(nr.fans.clone());

        for (i, ctrl) in nr.controls.iter().enumerate() {
            let mut c = ctrl.clone();
            if let (Some(r), Some(n)) = (&engine.ring0, engine.nct.as_mut()) {
                if let Some(cfg) = configs.get(&c.id) {
                    match cfg.Mode {
                        FanMode::Default => {
                            n.set_control(r, i, None);
                            c.output_percent = None;
                        }
                        FanMode::Manual => {
                            let manual = (cfg.ManualPercent.round() as f32).clamp(0.0, 100.0);
                            n.set_control(r, i, Some(manual));
                            c.output_percent = Some(manual);
                        }
                        FanMode::Curve => match resolve_temp(&cfg.TempSource, &temps) {
                            Some(t) => {
                                let pct = curve::evaluate(&cfg.CurvePoints, t);
                                n.set_control(r, i, Some(pct));
                                last_applied.insert(c.id.clone(), pct);
                                c.output_percent = Some(pct);
                            }
                            None => {
                                c.warning = Some("温度源不可用，保持上次输出".to_string());
                                c.output_percent = if let Some(&last) = last_applied.get(&c.id) {
                                    Some(last)
                                } else if n.is_software_controlled(i) {
                                    Some(n.last_written(i))
                                } else {
                                    None
                                };
                            }
                        },
                    }
                }
            }
            let paired_fan_id = c.id.replace("/control/", "/fan/");
            c.paired_rpm = fans
                .iter()
                .find(|f| f.id == paired_fan_id)
                .and_then(|f| f.value);
            controls.push(c);
        }

        if let Some(n) = &engine.nct {
            devices.push(build_device(
                n.hw_id(),
                nct67xx::HW_GROUP,
                n.hw_name(),
                nct67xx::HW_TYPE,
                &nr.sensors,
            ));
        }
    }

    // ---- GPU ----
    if let Some(g) = &engine.gpu {
        let gpu_loads = g.update();
        let mut dump = Vec::new();
        for (reading, sdump) in gpu_loads {
            let _ = reading;
            dump.push(sdump);
        }
        devices.push(build_device(
            gpu::HW_ID,
            gpu::HW_GROUP,
            &g.name,
            g.type_text(),
            &dump,
        ));
    }

    // ---- Memory ----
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

    // Stable ordering by group priority (CPU, GPU, 主板, 存储, 内存, 其他).
    devices.sort_by_key(|d| group_priority(&d.group));

    let now = current_local_time();
    let timestamp = format!("{:02}:{:02}:{:02}", now.hour, now.minute, now.second);
    let update_ms = sw.elapsed().as_secs_f64() * 1000.0;
    let live_cpu = engine
        .ring0
        .as_ref()
        .map(|r| cpuz::poll_live(r, engine.bus_mhz));

    Snapshot {
        temps,
        fans,
        controls,
        devices,
        timestamp,
        update_ms,
        error: None,
        live_cpu,
    }
}

fn resolve_temp(source_id: &str, temps: &[Reading]) -> Option<f32> {
    if source_id == MAX_TEMP_ID {
        let mut max: Option<f32> = None;
        for t in temps {
            if let Some(v) = t.value {
                if max.map(|m| v > m).unwrap_or(true) {
                    max = Some(v);
                }
            }
        }
        return max;
    }
    temps
        .iter()
        .find(|t| t.id == source_id)
        .and_then(|t| t.value)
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
            matches!(
                d.stype,
                SType::Temperature | SType::Fan | SType::Control | SType::Power | SType::Load
            )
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
