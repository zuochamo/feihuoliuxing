//! Linux 版性能跑分：CPU / 内存 / 磁盘（GPU 算力项在 Linux 版暂不测试，会给出说明）。
use crate::config;
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CPU_OPS_PER_POINT: f64 = 225_000.0;
const CPU_ROUNDS: usize = 3;
const MEM_ROUNDS: usize = 3;
const DISK_FILE_SIZE: u64 = 256 * 1024 * 1024;
const MAX_HISTORY: usize = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BenchStage {
    CpuSingle,
    CpuMulti,
    GpuCore,
    GpuMem,
    MemBandwidth,
    MemLatency,
    DiskSeqWrite,
    DiskSeqRead,
    DiskRandRead,
    DiskRandWrite,
}

impl BenchStage {
    pub const ALL: [BenchStage; 10] = [
        BenchStage::CpuSingle,
        BenchStage::CpuMulti,
        BenchStage::GpuCore,
        BenchStage::GpuMem,
        BenchStage::MemBandwidth,
        BenchStage::MemLatency,
        BenchStage::DiskSeqWrite,
        BenchStage::DiskSeqRead,
        BenchStage::DiskRandRead,
        BenchStage::DiskRandWrite,
    ];

    pub fn index(self) -> usize {
        match self {
            BenchStage::CpuSingle => 0,
            BenchStage::CpuMulti => 1,
            BenchStage::GpuCore => 2,
            BenchStage::GpuMem => 3,
            BenchStage::MemBandwidth => 4,
            BenchStage::MemLatency => 5,
            BenchStage::DiskSeqWrite => 6,
            BenchStage::DiskSeqRead => 7,
            BenchStage::DiskRandRead => 8,
            BenchStage::DiskRandWrite => 9,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            BenchStage::CpuSingle => "CPU 单核",
            BenchStage::CpuMulti => "CPU 多核",
            BenchStage::GpuCore => "GPU 算力",
            BenchStage::GpuMem => "显存带宽",
            BenchStage::MemBandwidth => "内存带宽",
            BenchStage::MemLatency => "内存延迟",
            BenchStage::DiskSeqWrite => "磁盘顺序写",
            BenchStage::DiskSeqRead => "磁盘顺序读",
            BenchStage::DiskRandRead => "磁盘随机读",
            BenchStage::DiskRandWrite => "磁盘随机写",
        }
    }
}

pub enum BenchEvent {
    Stage { stage: BenchStage, progress: f32 },
    Done(BenchReport),
    Failed(String),
}

pub struct BenchEnv {
    pub cpu_name: String,
    pub cores: usize,
    pub total_memory: String,
    pub drive: String,
    pub disk_model: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BenchReport {
    pub timestamp: u64,
    pub time: String,
    pub cpu_name: String,
    pub cores: usize,
    pub total_memory: String,
    pub cpu_single_mops: f64,
    pub cpu_multi_mops: f64,
    #[serde(default)]
    pub cpu_single_spread_pct: f64,
    #[serde(default)]
    pub cpu_multi_spread_pct: f64,
    pub cpu_single_score: u32,
    pub cpu_multi_score: u32,
    #[serde(default)]
    pub gpu_name: String,
    #[serde(default)]
    pub gpu_flops_gflops: f64,
    #[serde(default)]
    pub gpu_mem_gbps: f64,
    #[serde(default)]
    pub gpu_score: u32,
    #[serde(default)]
    pub gpu_note: Option<String>,
    pub mem_bandwidth_gbps: f64,
    pub mem_latency_ns: f64,
    pub mem_score: u32,
    pub disk_drive: String,
    pub disk_model: String,
    pub disk_seq_read_mbs: f64,
    pub disk_seq_write_mbs: f64,
    pub disk_rand_read_iops: f64,
    pub disk_rand_write_iops: f64,
    pub disk_score: u32,
    pub total_score: u32,
    #[serde(default)]
    pub scoring_version: u32,
    #[serde(default)]
    pub peak_cpu_temp: Option<f32>,
    #[serde(default)]
    pub peak_fan_rpm: Option<f32>,
}

fn emit(tx: &Sender<BenchEvent>, stage: BenchStage, progress: f32) {
    let _ = tx.send(BenchEvent::Stage { stage, progress: progress.clamp(0.0, 1.0) });
}

pub fn spawn(env: BenchEnv) -> Receiver<BenchEvent> {
    let (tx, rx) = mpsc::channel();
    let tx2 = tx.clone();
    let res = thread::Builder::new()
        .name("benchmark".to_string())
        .spawn(move || match run(&tx, env) {
            Ok(report) => {
                let _ = tx.send(BenchEvent::Done(report));
            }
            Err(err) => {
                let _ = tx.send(BenchEvent::Failed(err));
            }
        });
    if let Err(e) = res {
        let _ = tx2.send(BenchEvent::Failed(format!("无法启动跑分线程：{}", e)));
    }
    rx
}

fn run(tx: &Sender<BenchEvent>, env: BenchEnv) -> Result<BenchReport, String> {
    let cores = env.cores.max(1);
    let (single_ops, single_mops, single_spread) = bench_cpu_single(tx);
    let (multi_ops, multi_mops, multi_spread) = bench_cpu_multi(tx, cores);
    emit(tx, BenchStage::GpuCore, 1.0);
    emit(tx, BenchStage::GpuMem, 1.0);
    let gpu_note = Some("Linux 版暂不提供 GPU 通用计算跑分".to_string());
    let mem_bw = bench_mem_bandwidth(tx)?;
    let mem_lat = bench_mem_latency(tx)?;
    let disk = bench_disk(tx, &env.drive)?;

    let single_score = (single_ops / CPU_OPS_PER_POINT).round().max(1.0) as u32;
    let multi_score = (multi_ops / CPU_OPS_PER_POINT).round().max(1.0) as u32;
    let mem_score = ((mem_bw * 50.0) + (180.0 - mem_lat).clamp(0.0, 180.0) * 1.8).round().max(1.0) as u32;
    let disk_raw = disk.seq_read_mbs * 0.25
        + disk.seq_write_mbs * 0.20
        + disk.rand_read_iops * 0.012
        + disk.rand_write_iops * 0.008;
    let disk_score = (disk_raw.max(0.0).sqrt() * 25.0).round().max(1.0) as u32;
    let weighted = single_score as f64 * 0.15 + multi_score as f64 * 0.30 + mem_score as f64 * 0.10 + disk_score as f64 * 0.25;
    let total_score = (weighted / 0.80).round().max(1.0) as u32;

    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let st = crate::win::current_local_time();
    Ok(BenchReport {
        timestamp,
        time: format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            st.year, st.month, st.day, st.hour, st.minute, st.second
        ),
        cpu_name: env.cpu_name,
        cores,
        total_memory: env.total_memory,
        cpu_single_mops: round1(single_mops),
        cpu_multi_mops: round1(multi_mops),
        cpu_single_spread_pct: round1(single_spread),
        cpu_multi_spread_pct: round1(multi_spread),
        cpu_single_score: single_score,
        cpu_multi_score: multi_score,
        gpu_name: String::new(),
        gpu_flops_gflops: 0.0,
        gpu_mem_gbps: 0.0,
        gpu_score: 0,
        gpu_note,
        mem_bandwidth_gbps: round2(mem_bw),
        mem_latency_ns: round1(mem_lat),
        mem_score,
        disk_drive: env.drive,
        disk_model: env.disk_model,
        disk_seq_read_mbs: round1(disk.seq_read_mbs),
        disk_seq_write_mbs: round1(disk.seq_write_mbs),
        disk_rand_read_iops: disk.rand_read_iops.round(),
        disk_rand_write_iops: disk.rand_write_iops.round(),
        disk_score,
        total_score,
        scoring_version: 2,
        peak_cpu_temp: None,
        peak_fan_rpm: None,
    })
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}
fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn median(mut values: Vec<f64>) -> f64 {
    values.retain(|v| v.is_finite());
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = values.len();
    if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) / 2.0
    }
}

fn spread_pct(values: &[f64], median_value: f64) -> f64 {
    let finite: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if finite.len() < 2 || median_value <= 0.0 {
        return 0.0;
    }
    let min = finite.iter().copied().fold(f64::INFINITY, f64::min);
    let max = finite.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    ((max - min) / median_value * 100.0).max(0.0)
}

fn cpu_unit(seed: u64, iters: u64) -> u64 {
    let mut x = seed | 1;
    let mut acc = x;
    for _ in 0..iters {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        acc = acc.wrapping_add(x).rotate_left(7);
        let f = (acc as f64) * 1.0000001e-9 + 1.234567;
        acc ^= f.sqrt().to_bits().rotate_left(11);
    }
    std::hint::black_box(acc)
}

fn bench_cpu_single(tx: &Sender<BenchEvent>) -> (f64, f64, f64) {
    emit(tx, BenchStage::CpuSingle, 0.0);
    std::hint::black_box(cpu_unit(0x9e37_79b9, 250_000));
    let round_budget = Duration::from_millis(700);
    let total_secs = round_budget.as_secs_f64() * CPU_ROUNDS as f64;
    let overall = Instant::now();
    let mut last = Instant::now();
    let chunk = 200_000u64;
    let mut samples = Vec::with_capacity(CPU_ROUNDS);
    for round in 0..CPU_ROUNDS {
        let start = Instant::now();
        let mut iters = 0u64;
        let mut acc = 0u64;
        while start.elapsed() < round_budget {
            acc ^= cpu_unit(0x51ed_2701u64.wrapping_add((round as u64) << 40).wrapping_add(iters), chunk);
            iters += chunk;
            if last.elapsed() >= Duration::from_millis(60) {
                last = Instant::now();
                emit(tx, BenchStage::CpuSingle, (overall.elapsed().as_secs_f64() / total_secs).min(0.98) as f32);
            }
        }
        std::hint::black_box(acc);
        let secs = start.elapsed().as_secs_f64().max(0.001);
        samples.push(iters as f64 / secs);
    }
    let ops = median(samples.clone());
    let spread = spread_pct(&samples, ops);
    emit(tx, BenchStage::CpuSingle, 1.0);
    (ops, ops / 1_000_000.0, spread)
}

fn bench_cpu_multi(tx: &Sender<BenchEvent>, threads: usize) -> (f64, f64, f64) {
    emit(tx, BenchStage::CpuMulti, 0.0);
    let threads = threads.max(1);
    let round_budget = Duration::from_millis(750);
    let total_secs = (round_budget.as_secs_f64() + 0.05) * CPU_ROUNDS as f64;
    let overall = Instant::now();
    let mut last = Instant::now();
    let mut samples = Vec::with_capacity(CPU_ROUNDS);
    for round in 0..CPU_ROUNDS {
        let barrier = Arc::new(Barrier::new(threads + 1));
        let mut handles = Vec::with_capacity(threads);
        for i in 0..threads {
            let b = barrier.clone();
            let seed = 0x1234_5678_9abc_def0u64 ^ ((round as u64) << 48) ^ ((i as u64) << 16);
            handles.push(thread::spawn(move || {
                b.wait();
                let start = Instant::now();
                let mut iters = 0u64;
                let mut acc = 0u64;
                let chunk = 200_000u64;
                while start.elapsed() < round_budget {
                    acc ^= cpu_unit(seed.wrapping_add(iters), chunk);
                    iters += chunk;
                }
                std::hint::black_box(acc);
                (iters, Instant::now())
            }));
        }
        barrier.wait();
        let start = Instant::now();
        while handles.iter().any(|h| !h.is_finished()) {
            if last.elapsed() >= Duration::from_millis(60) {
                last = Instant::now();
                emit(tx, BenchStage::CpuMulti, (overall.elapsed().as_secs_f64() / total_secs).min(0.98) as f32);
            }
            thread::sleep(Duration::from_millis(20));
        }
        let mut total = 0u64;
        let mut end = start;
        for h in handles {
            if let Ok((iters, t)) = h.join() {
                total = total.wrapping_add(iters);
                if t > end {
                    end = t;
                }
            }
        }
        let secs = end.duration_since(start).as_secs_f64().max(0.001);
        samples.push(total as f64 / secs);
    }
    let ops = median(samples.clone());
    let spread = spread_pct(&samples, ops);
    emit(tx, BenchStage::CpuMulti, 1.0);
    (ops, ops / 1_000_000.0, spread)
}

fn bench_mem_bandwidth(tx: &Sender<BenchEvent>) -> Result<f64, String> {
    emit(tx, BenchStage::MemBandwidth, 0.0);
    let n = 3_000_000usize;
    let mut a = vec![0u64; n];
    let mut b = vec![0u64; n];
    let mut c = vec![0u64; n];
    for i in 0..n {
        a[i] = (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x1234_5678;
        b[i] = (i as u64).rotate_left(17) ^ 0x9e37_79b9;
    }
    for i in 0..n {
        c[i] = a[i].wrapping_mul(3).wrapping_add(b[i] ^ (i as u64).rotate_left(17));
    }
    std::hint::black_box(&c);
    let round_budget = Duration::from_millis(600);
    let total_secs = round_budget.as_secs_f64() * MEM_ROUNDS as f64;
    let overall = Instant::now();
    let mut last = Instant::now();
    let mut samples = Vec::with_capacity(MEM_ROUNDS);
    for _ in 0..MEM_ROUNDS {
        let start = Instant::now();
        let mut passes = 0u64;
        while start.elapsed() < round_budget {
            for i in 0..n {
                c[i] = a[i].wrapping_mul(3).wrapping_add(b[i] ^ (i as u64).rotate_left(17));
            }
            std::hint::black_box(&c);
            passes += 1;
            if last.elapsed() >= Duration::from_millis(60) {
                last = Instant::now();
                emit(tx, BenchStage::MemBandwidth, (overall.elapsed().as_secs_f64() / total_secs).min(0.98) as f32);
            }
        }
        let secs = start.elapsed().as_secs_f64().max(0.001);
        let bytes = passes as f64 * n as f64 * 24.0;
        samples.push(bytes / secs / 1e9);
    }
    let gbps = median(samples);
    emit(tx, BenchStage::MemBandwidth, 1.0);
    Ok(gbps)
}

fn build_perm(n: usize) -> Vec<u64> {
    let mut next: Vec<u64> = (0..n as u64).collect();
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for i in (1..n).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let j = (state as usize) % (i + 1);
        next.swap(i, j);
    }
    next
}

fn bench_mem_latency(tx: &Sender<BenchEvent>) -> Result<f64, String> {
    emit(tx, BenchStage::MemLatency, 0.0);
    let n = 1usize << 22;
    let next = build_perm(n);
    let mut idx = 0usize;
    for _ in 0..50_000 {
        idx = next[idx] as usize;
    }
    std::hint::black_box(idx);
    let round_budget = Duration::from_millis(600);
    let total_secs = round_budget.as_secs_f64() * MEM_ROUNDS as f64;
    let overall = Instant::now();
    let mut last = Instant::now();
    let chunk = 100_000u64;
    let mut samples = Vec::with_capacity(MEM_ROUNDS);
    for _ in 0..MEM_ROUNDS {
        let start = Instant::now();
        let mut hops = 0u64;
        while start.elapsed() < round_budget {
            for _ in 0..chunk {
                idx = next[idx] as usize;
            }
            hops += chunk;
            std::hint::black_box(idx);
            if last.elapsed() >= Duration::from_millis(60) {
                last = Instant::now();
                emit(tx, BenchStage::MemLatency, (overall.elapsed().as_secs_f64() / total_secs).min(0.98) as f32);
            }
        }
        let secs = start.elapsed().as_secs_f64().max(0.001);
        samples.push(secs * 1e9 / hops.max(1) as f64);
    }
    let ns = median(samples);
    emit(tx, BenchStage::MemLatency, 1.0);
    Ok(ns)
}

struct DiskResult {
    seq_read_mbs: f64,
    seq_write_mbs: f64,
    rand_read_iops: f64,
    rand_write_iops: f64,
}

fn next_rand(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

struct TempGuard {
    path: PathBuf,
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn bench_disk(tx: &Sender<BenchEvent>, drive: &str) -> Result<DiskResult, String> {
    let root = if drive.trim().is_empty() { "/".to_string() } else { drive.trim().to_string() };
    let dir = PathBuf::from(&root);
    let path = dir.join(".fhlx_bench_temp.tmp");
    let _guard = TempGuard { path: path.clone() };
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)
        .map_err(|e| format!("无法在 {} 创建测试文件：{}", root, e))?;

    // 顺序写
    emit(tx, BenchStage::DiskSeqWrite, 0.0);
    let buf = vec![0x5Au8; 1024 * 1024];
    let start = Instant::now();
    let chunks = DISK_FILE_SIZE / 1024 / 1024;
    for i in 0..chunks {
        file.write_all(&buf).map_err(|e| e.to_string())?;
        if i % 16 == 0 {
            emit(tx, BenchStage::DiskSeqWrite, i as f32 / chunks as f32);
        }
    }
    file.sync_all().ok();
    let secs = start.elapsed().as_secs_f64().max(0.001);
    let seq_write_mbs = DISK_FILE_SIZE as f64 / secs / 1e6;
    emit(tx, BenchStage::DiskSeqWrite, 1.0);

    // 顺序读
    emit(tx, BenchStage::DiskSeqRead, 0.0);
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut rbuf = vec![0u8; 1024 * 1024];
    let start = Instant::now();
    for i in 0..chunks {
        file.read_exact(&mut rbuf).map_err(|e| e.to_string())?;
        if i % 16 == 0 {
            emit(tx, BenchStage::DiskSeqRead, i as f32 / chunks as f32);
        }
    }
    let secs = start.elapsed().as_secs_f64().max(0.001);
    let seq_read_mbs = DISK_FILE_SIZE as f64 / secs / 1e6;
    emit(tx, BenchStage::DiskSeqRead, 1.0);

    // 随机读（4K）
    let blocks = DISK_FILE_SIZE / 4096;
    let mut rng = 0x2545F4914F6CDD1Du64;
    let ops = 8000u64;
    let start = Instant::now();
    let mut small = [0u8; 4096];
    for i in 0..ops {
        let off = (next_rand(&mut rng) % blocks) * 4096;
        file.seek(SeekFrom::Start(off)).ok();
        file.read_exact(&mut small).ok();
        if i % 500 == 0 {
            emit(tx, BenchStage::DiskRandRead, i as f32 / ops as f32);
        }
    }
    let secs = start.elapsed().as_secs_f64().max(0.001);
    let rand_read_iops = ops as f64 / secs;
    emit(tx, BenchStage::DiskRandRead, 1.0);

    // 随机写（4K）
    let start = Instant::now();
    for i in 0..ops {
        let off = (next_rand(&mut rng) % blocks) * 4096;
        file.seek(SeekFrom::Start(off)).ok();
        file.write_all(&small).ok();
        if i % 500 == 0 {
            emit(tx, BenchStage::DiskRandWrite, i as f32 / ops as f32);
        }
    }
    file.sync_all().ok();
    let secs = start.elapsed().as_secs_f64().max(0.001);
    let rand_write_iops = ops as f64 / secs;
    emit(tx, BenchStage::DiskRandWrite, 1.0);

    Ok(DiskResult {
        seq_read_mbs,
        seq_write_mbs,
        rand_read_iops,
        rand_write_iops,
    })
}

pub fn fixed_drives() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(text) = std::fs::read_to_string("/proc/mounts") {
        for line in text.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 3 {
                continue;
            }
            let mp = parts[1];
            let fs = parts[2];
            if !mp.starts_with('/') || mp.starts_with("/proc") || mp.starts_with("/sys") || mp.starts_with("/dev") || mp.starts_with("/run") || mp.starts_with("/snap") || mp.starts_with("/boot/efi") {
                continue;
            }
            if matches!(fs, "tmpfs" | "devtmpfs" | "overlay" | "squashfs" | "proc" | "sysfs" | "cgroup" | "cgroup2" | "efivarfs") {
                continue;
            }
            if !out.contains(&mp.to_string()) {
                out.push(mp.to_string());
            }
        }
    }
    if out.is_empty() {
        out.push("/".to_string());
    }
    if let Some(pos) = out.iter().position(|d| d == "/") {
        let root = out.remove(pos);
        out.insert(0, root);
    }
    out
}

pub fn history_path() -> PathBuf {
    config::config_dir().join("bench_history.json")
}

pub fn load_history() -> Vec<BenchReport> {
    let Ok(text) = std::fs::read_to_string(history_path()) else {
        return Vec::new();
    };
    let mut list: Vec<BenchReport> = serde_json::from_str(&text).unwrap_or_default();
    list.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    list.truncate(MAX_HISTORY);
    list
}

pub fn save_history(list: &[BenchReport]) -> Result<(), String> {
    let dir = config::config_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
    let path = history_path();
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}