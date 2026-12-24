use crate::hw::{SensorDump, SType};
use crate::model::{fmt_0_1, fmt_0_2, Reading};
use crate::ring0::Ring0;
use crate::win::{GetCurrentThread, NamedMutex, SetThreadAffinityMask};
use std::arch::x86_64::{__cpuid_count, _rdtsc};
use std::ffi::c_void;
use std::time::Instant;

pub const HW_ID: &str = "/amdcpu/0";
pub const HW_GROUP: &str = "CPU";
pub const HW_TYPE: &str = "处理器";

const MSR_PWR_UNIT: u32 = 0xC001_0299;
const MSR_CORE_ENERGY_STAT: u32 = 0xC001_029A;
const MSR_PKG_ENERGY_STAT: u32 = 0xC001_029B;
const MSR_HARDWARE_PSTATE_STATUS: u32 = 0xC001_0293;
const MSR_PSTATE_0: u32 = 0xC001_0064;

const SMN_THM_TCON_CUR_TMP: u32 = 0x0005_9800;
const SMN_SVI: u32 = 0x0005_A000;

const PCI_CONTROL_REG: u8 = 0x60;
const ENERGY_UNIT: f64 = 15.3e-6;

#[derive(Clone)]
struct Topo {
    logical: usize,
    core_idx: usize,
    thread_idx: usize,
    threads_in_core: usize,
}

struct CoreState {
    logical: usize,
    last_energy: Option<(Instant, u32)>,
}

pub struct AmdCpu {
    name: String,
    vendor: String,
    family: u32,
    model: u32,
    cores: usize,
    threads: Vec<Topo>,
    tsc_freq_mhz: f64,
    pkg_energy: Option<(Instant, u32)>,
    core_states: Vec<CoreState>,
    idle_prev: Vec<(i64, i64)>,
    thread_loads: Vec<f32>,
    total_load: f32,
    max_load: f32,
    loads_available: bool,
}

impl AmdCpu {
    pub fn detect() -> Option<Self> {
        let leaf0 = unsafe { __cpuid_count(0, 0) };
        let mut vendor_bytes = Vec::with_capacity(12);
        vendor_bytes.extend_from_slice(&leaf0.ebx.to_le_bytes());
        vendor_bytes.extend_from_slice(&leaf0.edx.to_le_bytes());
        vendor_bytes.extend_from_slice(&leaf0.ecx.to_le_bytes());
        let vendor = String::from_utf8_lossy(&vendor_bytes).to_string();

        let leaf1 = unsafe { __cpuid_count(1, 0) };
        let base_family = (leaf1.eax >> 8) & 0xF;
        let ext_family = (leaf1.eax >> 20) & 0xFF;
        let family = base_family + ext_family;
        let base_model = (leaf1.eax >> 4) & 0xF;
        let ext_model = (leaf1.eax >> 16) & 0xF;
        let model = (ext_model << 4) | base_model;

        let ext_max = unsafe { __cpuid_count(0x8000_0000, 0) }.eax;
        let mut name_bytes = Vec::with_capacity(48);
        if ext_max >= 0x8000_0004 {
            for leaf in 0x8000_0002u32..=0x8000_0004 {
                let r = unsafe { __cpuid_count(leaf, 0) };
                name_bytes.extend_from_slice(&r.eax.to_le_bytes());
                name_bytes.extend_from_slice(&r.ebx.to_le_bytes());
                name_bytes.extend_from_slice(&r.ecx.to_le_bytes());
                name_bytes.extend_from_slice(&r.edx.to_le_bytes());
            }
        }
        let name = String::from_utf8_lossy(&name_bytes)
            .trim_matches(|c: char| c == '\0' || c == ' ')
            .to_string();

        if vendor != "AuthenticAMD" || family != 0x17 {
            return None;
        }

        let logical_count = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);

        // Topology: AMD CPUID Fn8000001E_EBX gives core id + threads per core.
        let mut raw = Vec::new();
        for logical in 0..logical_count {
            let (core_id, threads_per_core, node_id) = with_affinity(logical, || unsafe {
                let r = __cpuid_count(0x8000_001E, 0);
                (r.ebx & 0xFF, ((r.ebx >> 8) & 0xFF) + 1, r.ecx & 0xFF)
            });
            let _ = node_id;
            raw.push((logical, core_id, threads_per_core));
        }
        raw.sort_by_key(|&(_, core_id, _)| core_id);

        let mut threads = Vec::with_capacity(logical_count);
        let mut core_idx: isize = -1;
        let mut last_core_id: Option<u32> = None;
        let mut thread_in_core = 0usize;
        for &(logical, core_id, _) in &raw {
            if last_core_id != Some(core_id) {
                core_idx += 1;
                last_core_id = Some(core_id);
                thread_in_core = 0;
            }
            let threads_per_core = raw.iter().filter(|&&(_, id, _)| id == core_id).count().max(1);
            threads.push(Topo {
                logical,
                core_idx: core_idx as usize,
                thread_idx: thread_in_core,
                threads_in_core: threads_per_core,
            });
            thread_in_core += 1;
        }
        let cores = core_idx.max(0) as usize + 1;

        let tsc_freq_mhz = estimate_tsc_frequency();
        let core_states = (0..cores)
            .map(|c| CoreState {
                logical: threads.iter().find(|t| t.core_idx == c).map(|t| t.logical).unwrap_or(0),
                last_energy: None,
            })
            .collect();

        let (idle_prev, loads_available) = match read_cpu_times() {
            Some((idle, total)) => (idle.into_iter().zip(total).collect(), true),
            None => (Vec::new(), false),
        };

        Some(Self {
            name,
            vendor,
            family,
            model,
            cores,
            threads,
            tsc_freq_mhz,
            pkg_energy: None,
            core_states,
            idle_prev,
            thread_loads: vec![0.0; logical_count],
            total_load: 0.0,
            max_load: 0.0,
            loads_available,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn cores(&self) -> usize {
        self.cores
    }

    fn temp_offset(&self) -> f32 {
        let n = &self.name;
        if n.is_empty() {
            0.0
        } else if n.contains("1600X") || n.contains("1700X") || n.contains("1800X") {
            -20.0
        } else if n.contains("Threadripper 19") || n.contains("Threadripper 29") {
            -27.0
        } else if n.contains("2700X") {
            -10.0
        } else {
            0.0
        }
    }

    pub fn update(&mut self, r0: &Ring0) -> (Vec<Reading>, Vec<SensorDump>) {
        let mut temps = Vec::new();
        let mut sensors = Vec::new();
        let _ = &self.vendor;
        let _ = (&self.family, &self.model);

        // ---- Processor-level sensors ----
        let first_logical = self.threads.first().map(|t| t.logical).unwrap_or(0);
        let mut pkg_power: Option<f32> = None;
        let mut temp_core_tctl: Option<f32> = None;
        let mut temp_core_tdie: Option<f32> = None;
        let mut temp_core_tctl_tdie: Option<f32> = None;
        let mut core_voltage: Option<f32> = None;
        let mut soc_voltage: Option<f32> = None;
        let mut bus_clock: Option<f32> = None;

        with_affinity(first_logical, || {
            let _ = r0.read_msr(MSR_PWR_UNIT);
            let now = Instant::now();
            let pkg_energy_val = r0.read_msr(MSR_PKG_ENERGY_STAT).map(|v| v as u32);

            if let Some(energy) = pkg_energy_val {
                match self.pkg_energy {
                    None => self.pkg_energy = Some((now, energy)),
                    Some((last_t, last_v)) => {
                        let dt = now.duration_since(last_t).as_secs_f64();
                        let pwr: i64 = if last_v <= energy {
                            (energy - last_v) as i64
                        } else {
                            (0xFFFF_FFFFu64 - last_v as u64 + energy as u64) as i64
                        };
                        self.pkg_energy = Some((now, energy));
                        if dt > 0.0 {
                            let energy_j = ENERGY_UNIT * pwr as f64 / dt;
                            if !energy_j.is_nan() {
                                pkg_power = Some(energy_j as f32);
                            }
                        }
                    }
                }
            }

            if let Some(lock) = NamedMutex::acquire("Global\\Access_PCI") {
                let smn = |addr: u32| -> u32 {
                    r0.pci_write(0x00, PCI_CONTROL_REG, addr);
                    r0.pci_read(0x00, PCI_CONTROL_REG + 4).unwrap_or(0xFFFF_FFFF)
                };
                let temperature = smn(SMN_THM_TCON_CUR_TMP);
                let svi0_tfn = smn(SMN_SVI + 0x8);

                let (plane0_off, plane1_off) = match self.model {
                    0x31 => (SMN_SVI + 0x14, SMN_SVI + 0x10),
                    0x71 | 0x21 | 0x61 | 0x44 => (SMN_SVI + 0x10, SMN_SVI + 0xC),
                    _ => (SMN_SVI + 0xC, SMN_SVI + 0x10),
                };
                let tel_plane0 = smn(plane0_off);
                let tel_plane1 = smn(plane1_off);
                drop(lock);

                // Temperature
                let temp_offset_flag = (temperature & 0x80000) != 0;
                let raw_temp = ((temperature >> 21) * 125) as f32 * 0.001f32;
                let mut t = raw_temp;
                if temp_offset_flag {
                    t -= 49.0;
                }
                let offset = self.temp_offset();
                if offset < 0.0 {
                    temp_core_tctl = Some(t);
                    temp_core_tdie = Some(t + offset);
                } else {
                    temp_core_tctl_tdie = Some(t);
                }

                // Voltages
                const VID_STEP: f64 = 0.00625;
                let mut tfn = svi0_tfn;
                if self.model == 0x61 || self.model == 0x44 {
                    tfn |= 0x01 | 0x02;
                }
                if (tfn & 0x01) == 0 {
                    let vid = ((tel_plane0 >> 16) & 0xFF) as f64;
                    core_voltage = Some((1.550 - VID_STEP * vid) as f32);
                }
                if matches!(self.model, 0x11 | 0x21 | 0x71 | 0x31) || (tfn & 0x02) == 0 {
                    let vid = ((tel_plane1 >> 16) & 0xFF) as f64;
                    soc_voltage = Some((1.550 - VID_STEP * vid) as f32);
                }
            }

            // Bus clock from P-State 0
            if let Some(pstate0) = r0.read_msr(MSR_PSTATE_0) {
                let eax = pstate0 as u32;
                let dfs_id = ((eax >> 8) & 0x3F) as f64;
                let fid = (eax & 0xFF) as f64;
                if dfs_id > 0.0 {
                    let multiplier = 2.0 * fid / dfs_id;
                    if multiplier > 0.0 && self.tsc_freq_mhz > 0.0 {
                        bus_clock = Some((self.tsc_freq_mhz / multiplier) as f32);
                    }
                }
            }
        });

        // Bus speed first (index 0), then core clocks.
        let bus_value = bus_clock.unwrap_or(0.0);
        let core_clock_base = if bus_value > 0.0 { (bus_value as f64) * 2.0 } else { 200.0 };

        // ---- Core-level sensors ----
        struct CoreSample {
            clock: Option<f32>,
            power: Option<f32>,
            vid: Option<f32>,
        }
        let mut core_samples: Vec<CoreSample> = Vec::with_capacity(self.cores);
        for c in 0..self.cores {
            let logical = self.core_states[c].logical;
            let mut sample = CoreSample { clock: None, power: None, vid: None };
            with_affinity(logical, || {
                let _ = r0.read_msr(MSR_PWR_UNIT);
                let now = Instant::now();
                let core_energy = r0.read_msr(MSR_CORE_ENERGY_STAT).map(|v| v as u32);
                if let Some(energy) = core_energy {
                    match self.core_states[c].last_energy {
                        None => self.core_states[c].last_energy = Some((now, energy)),
                        Some((last_t, last_v)) => {
                            let dt = now.duration_since(last_t).as_secs_f64();
                            let pwr: i64 = if last_v <= energy {
                                (energy - last_v) as i64
                            } else {
                                (0xFFFF_FFFFu64 - last_v as u64 + energy as u64) as i64
                            };
                            self.core_states[c].last_energy = Some((now, energy));
                            if dt > 0.0 {
                                let e = ENERGY_UNIT * pwr as f64 / dt;
                                if !e.is_nan() {
                                    sample.power = Some(e as f32);
                                }
                            }
                        }
                    }
                }
                if let Some(pstate) = r0.read_msr(MSR_HARDWARE_PSTATE_STATUS) {
                    let eax = pstate as u32;
                    let vid = ((eax >> 14) & 0xFF) as f64;
                    let dfs_id = ((eax >> 8) & 0x3F) as f64;
                    let fid = (eax & 0xFF) as f64;
                    if dfs_id > 0.0 {
                        sample.clock = Some((fid / dfs_id * core_clock_base) as f32);
                    }
                    sample.vid = Some((1.550 - 0.00625 * vid) as f32);
                }
            });
            core_samples.push(sample);
        }

        // ---- CPU loads ----
        self.update_loads();

        // ---- Assemble sensor dump / readings (indices mirror LibreHardwareMonitor) ----

        // Power: Package = index 0, Core #n (SMU) = 1..
        if let Some(v) = pkg_power {
            sensors.push(SensorDump {
                stype: SType::Power,
                name: "Package".to_string(),
                display: format!("{} W", fmt_0_1(v)),
            });
        }
        for (c, s) in core_samples.iter().enumerate() {
            if let Some(v) = s.power {
                sensors.push(SensorDump {
                    stype: SType::Power,
                    name: format!("Core #{} (SMU)", c + 1),
                    display: format!("{} W", fmt_0_1(v)),
                });
            }
        }

        // Temperatures: indices 0 Tctl, 1 Tdie, 2 Tctl/Tdie
        let mut push_temp = |idx: usize, name: &str, value: Option<f32>| {
            if let Some(v) = value {
                temps.push(Reading {
                    id: format!("{}/temperature/{}", HW_ID, idx),
                    name: name.to_string(),
                    hardware_name: self.name.clone(),
                    group: HW_GROUP.to_string(),
                    value: Some(v),
                });
                sensors.push(SensorDump {
                    stype: SType::Temperature,
                    name: name.to_string(),
                    display: format!("{} °C", fmt_0_1(v)),
                });
            }
        };
        push_temp(0, "Core (Tctl)", temp_core_tctl);
        push_temp(1, "Core (Tdie)", temp_core_tdie);
        push_temp(2, "Core (Tctl/Tdie)", temp_core_tctl_tdie);

        // Voltages: 0 Core (SVI2 TFN), 1 SoC (SVI2 TFN), 2.. Core #n VID
        if let Some(v) = core_voltage {
            sensors.push(SensorDump {
                stype: SType::Voltage,
                name: "Core (SVI2 TFN)".to_string(),
                display: fmt_0_2(v),
            });
        }
        if let Some(v) = soc_voltage {
            sensors.push(SensorDump {
                stype: SType::Voltage,
                name: "SoC (SVI2 TFN)".to_string(),
                display: fmt_0_2(v),
            });
        }
        for (c, s) in core_samples.iter().enumerate() {
            if let Some(v) = s.vid {
                sensors.push(SensorDump {
                    stype: SType::Voltage,
                    name: format!("Core #{} VID", c + 1),
                    display: fmt_0_2(v),
                });
            }
        }

        // Clocks: 0 Bus Speed, 1.. Core #n
        if let Some(v) = bus_clock {
            sensors.push(SensorDump {
                stype: SType::Clock,
                name: "Bus Speed".to_string(),
                display: fmt_0_2(v),
            });
        }
        for (c, s) in core_samples.iter().enumerate() {
            if let Some(v) = s.clock {
                sensors.push(SensorDump {
                    stype: SType::Clock,
                    name: format!("Core #{}", c + 1),
                    display: fmt_0_2(v),
                });
            }
        }

        // Loads: 0 CPU Total, 1 CPU Core Max, thread loads from 2
        if self.loads_available {
            if self.cores > 1 {
                sensors.push(SensorDump {
                    stype: SType::Load,
                    name: "CPU Total".to_string(),
                    display: format!("{} %", fmt_0_1(self.total_load)),
                });
                sensors.push(SensorDump {
                    stype: SType::Load,
                    name: "CPU Core Max".to_string(),
                    display: format!("{} %", fmt_0_1(self.max_load)),
                });
            }
            let mut ordered: Vec<&Topo> = self.threads.iter().collect();
            ordered.sort_by_key(|t| (t.core_idx, t.thread_idx));
            for t in ordered {
                let core_name = if self.cores == 1 {
                    "CPU Core".to_string()
                } else {
                    format!("CPU Core #{}", t.core_idx + 1)
                };
                let name = if t.threads_in_core > 1 {
                    format!("{} Thread #{}", core_name, t.thread_idx + 1)
                } else {
                    core_name
                };
                let load = self.thread_loads.get(t.logical).copied().unwrap_or(0.0);
                sensors.push(SensorDump {
                    stype: SType::Load,
                    name,
                    display: format!("{} %", fmt_0_1(load)),
                });
            }
        }

        (temps, sensors)
    }

    fn update_loads(&mut self) {
        if !self.loads_available {
            return;
        }
        let Some((new_idle, new_total)) = read_cpu_times() else {
            return;
        };
        if new_total.len() != self.idle_prev.len() || new_idle.len() != new_total.len() {
            return;
        }
        for i in 0..new_total.len() {
            if new_total[i] - self.idle_prev[i].1 < 100_000 {
                return;
            }
        }
        let mut total_idle = 0.0f32;
        let mut count = 0usize;
        for i in 0..self.thread_loads.len().min(new_idle.len()) {
            let d_total = (new_total[i] - self.idle_prev[i].1) as f32;
            let d_idle = (new_idle[i] - self.idle_prev[i].0) as f32;
            let idle = if d_total > 0.0 { d_idle / d_total } else { 1.0 };
            let load = 100.0 * (1.0 - idle.min(1.0));
            self.thread_loads[i] = load;
            total_idle += idle;
            count += 1;
        }
        if count > 0 {
            let total = 1.0 - total_idle / count as f32;
            self.total_load = if total < 0.0 { 0.0 } else { total * 100.0 };
        } else {
            self.total_load = 0.0;
        }
        self.max_load = self.thread_loads.iter().cloned().fold(0.0f32, f32::max);
        self.idle_prev = new_idle.into_iter().zip(new_total).collect();
    }
}

fn read_cpu_times() -> Option<(Vec<i64>, Vec<i64>)> {
    const MAX_CPUS: usize = 64;
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct IdleInfo {
        idle: i64,
        c1: i64,
        c2: i64,
        c3: i64,
        c1t: u32,
        c2t: u32,
        c3t: u32,
        pad: u32,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct PerfInfo {
        idle: i64,
        kernel: i64,
        user: i64,
        dpc: i64,
        interrupt: i64,
        interrupt_count: u32,
        pad: u32,
    }
    let mut idle_buf = vec![IdleInfo::default(); MAX_CPUS];
    let mut idle_ret: u32 = 0;
    let mut perf_buf = vec![PerfInfo::default(); MAX_CPUS];
    let mut perf_ret: u32 = 0;

    let idle_size = std::mem::size_of::<IdleInfo>();
    let perf_size = std::mem::size_of::<PerfInfo>();
    unsafe {
        let st1 = crate::win::NtQuerySystemInformation(
            42,
            idle_buf.as_mut_ptr() as *mut c_void,
            (MAX_CPUS * idle_size) as u32,
            &mut idle_ret,
        );
        if st1 != 0 {
            return None;
        }
        let st2 = crate::win::NtQuerySystemInformation(
            8,
            perf_buf.as_mut_ptr() as *mut c_void,
            (MAX_CPUS * perf_size) as u32,
            &mut perf_ret,
        );
        if st2 != 0 {
            return None;
        }
    }
    let idle_count = (idle_ret as usize / idle_size).min(MAX_CPUS);
    let perf_count = (perf_ret as usize / perf_size).min(MAX_CPUS);
    let n = idle_count.min(perf_count);
    if n == 0 {
        return None;
    }
    let idle: Vec<i64> = idle_buf[..n].iter().map(|x| x.idle).collect();
    let total: Vec<i64> = perf_buf[..n].iter().map(|x| x.kernel + x.user).collect();
    Some((idle, total))
}

pub fn estimate_bus_clock(r0: &Ring0) -> Option<f32> {
    let pstate0 = r0.read_msr(MSR_PSTATE_0)?;
    let eax = pstate0 as u32;
    let dfs_id = ((eax >> 8) & 0x3F) as f64;
    let fid = (eax & 0xFF) as f64;
    if dfs_id <= 0.0 {
        return None;
    }
    let multiplier = 2.0 * fid / dfs_id;
    if multiplier <= 0.0 {
        return None;
    }
    let tsc = estimate_tsc_frequency();
    if tsc <= 0.0 {
        return None;
    }
    Some((tsc / multiplier) as f32)
}

fn estimate_tsc_frequency() -> f64 {
    fn measure(window_secs: f64) -> (f64, f64) {
        let t0 = Instant::now();
        let preload = std::time::Duration::from_secs_f64(0.001 * (window_secs / 0.025) + 0.001);
        while t0.elapsed() < preload {}
        let begin = t0.elapsed();
        let c0 = unsafe { _rdtsc() };
        let after_begin = t0.elapsed();
        let target = begin + std::time::Duration::from_secs_f64(window_secs);
        while t0.elapsed() < target {}
        let c1 = unsafe { _rdtsc() };
        let after_end = t0.elapsed();
        let delta = target.as_secs_f64() - begin.as_secs_f64();
        let freq_mhz = ((c1.wrapping_sub(c0)) as f64) / (delta * 1e6);
        let err = ((after_begin.as_secs_f64() - begin.as_secs_f64())
            + (after_end.as_secs_f64() - target.as_secs_f64()))
            / delta;
        (freq_mhz, err)
    }
    // Preload
    let _ = measure(0.0);
    let _ = measure(0.0);
    let mut best_freq = 0.0;
    let mut best_err = f64::MAX;
    for _ in 0..5 {
        let (f, e) = measure(0.025);
        if e < best_err {
            best_err = e;
            best_freq = f;
        }
        if best_err < 1e-4 {
            break;
        }
    }
    best_freq
}

fn with_affinity<R>(logical: usize, f: impl FnOnce() -> R) -> R {
    unsafe {
        let thread = GetCurrentThread();
        let prev = SetThreadAffinityMask(thread, 1usize << (logical.min(63)));
        let r = f();
        if prev != 0 {
            SetThreadAffinityMask(thread, prev);
        }
        r
    }
}
