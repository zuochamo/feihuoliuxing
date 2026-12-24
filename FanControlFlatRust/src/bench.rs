use crate::config;
use crate::win;
use serde::{Deserialize, Serialize};
use std::alloc::{alloc_zeroed, dealloc, Layout};
use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use winapi::shared::dxgi::{DXGI_ADAPTER_DESC, IDXGIDevice, IDXGIAdapter, IID_IDXGIDevice};
use winapi::shared::dxgiformat::DXGI_FORMAT_UNKNOWN;
use winapi::um::d3d11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS, D3D11_BOX, D3D11_BUFFER_DESC,
    D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_RESOURCE_MISC_BUFFER_STRUCTURED, D3D11_SDK_VERSION, D3D11_SHADER_RESOURCE_VIEW_DESC,
    D3D11_SUBRESOURCE_DATA, D3D11_UAV_DIMENSION_BUFFER,
    D3D11_UNORDERED_ACCESS_VIEW_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Buffer, ID3D11ComputeShader, ID3D11Device, ID3D11DeviceContext,
    ID3D11Resource, ID3D11ShaderResourceView, ID3D11UnorderedAccessView,
};
use winapi::um::d3dcommon::{
    D3D11_SRV_DIMENSION_BUFFER, D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, ID3DBlob,
};
use winapi::um::unknwnbase::IUnknown;
use winapi::um::winnt::HRESULT;

const CPU_OPS_PER_POINT: f64 = 225_000.0;
const CPU_ROUNDS: usize = 3;
const MEM_ROUNDS: usize = 3;
const GPU_ROUNDS: usize = 2;
const DISK_FILE_SIZE: u64 = 256 * 1024 * 1024;
const DISK_CHUNK: usize = 1024 * 1024;
const DISK_BLOCK: usize = 4096;
const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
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
    let _ = tx.send(BenchEvent::Stage {
        stage,
        progress: progress.clamp(0.0, 1.0),
    });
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
    let gpu = match bench_gpu(tx) {
        Ok(g) => g,
        Err(err) => {
            emit(tx, BenchStage::GpuCore, 1.0);
            emit(tx, BenchStage::GpuMem, 1.0);
            GpuResult {
                name: String::new(),
                gflops: 0.0,
                mem_gbps: 0.0,
                note: Some(err),
            }
        }
    };
    let mem_bw = bench_mem_bandwidth(tx)?;
    let mem_lat = bench_mem_latency(tx)?;
    let disk = bench_disk(tx, &env.drive)?;

    let single_score = (single_ops / CPU_OPS_PER_POINT).round().max(1.0) as u32;
    let multi_score = (multi_ops / CPU_OPS_PER_POINT).round().max(1.0) as u32;
    let mem_score = ((mem_bw * 50.0) + (180.0 - mem_lat).clamp(0.0, 180.0) * 1.8)
        .round()
        .max(1.0) as u32;
    let disk_raw = disk.seq_read_mbs * 0.25
        + disk.seq_write_mbs * 0.20
        + disk.rand_read_iops * 0.012
        + disk.rand_write_iops * 0.008;
    let disk_score = (disk_raw.max(0.0).sqrt() * 25.0).round().max(1.0) as u32;
    let gpu_available = gpu.note.is_none() && gpu.gflops > 0.0;
    // 归一化到与 CPU/内存/磁盘子项相近的分数区间，避免 GPU 单项支配综合分。
    let gpu_score = if gpu_available {
        (gpu.gflops * 0.06 + gpu.mem_gbps * 0.8).round().max(1.0) as u32
    } else {
        0
    };
    let mut weighted = single_score as f64 * 0.15
        + multi_score as f64 * 0.30
        + mem_score as f64 * 0.10
        + disk_score as f64 * 0.25;
    let mut weight_sum = 0.80;
    if gpu_available {
        weighted += gpu_score as f64 * 0.20;
        weight_sum = 1.0;
    }
    let total_score = (weighted / weight_sum).round().max(1.0) as u32;

    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    Ok(BenchReport {
        timestamp,
        time: local_time_string(),
        cpu_name: env.cpu_name,
        cores,
        total_memory: env.total_memory,
        cpu_single_mops: round1(single_mops),
        cpu_multi_mops: round1(multi_mops),
        cpu_single_spread_pct: round1(single_spread),
        cpu_multi_spread_pct: round1(multi_spread),
        cpu_single_score: single_score,
        cpu_multi_score: multi_score,
        gpu_name: gpu.name,
        gpu_flops_gflops: round1(gpu.gflops),
        gpu_mem_gbps: round1(gpu.mem_gbps),
        gpu_score,
        gpu_note: gpu.note,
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

fn local_time_string() -> String {
    let st = win::current_local_time();
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        st.year, st.month, st.day, st.hour, st.minute, st.second
    )
}

// ======================= CPU =======================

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
            acc ^= cpu_unit(
                0x51ed_2701u64
                    .wrapping_add((round as u64) << 40)
                    .wrapping_add(iters),
                chunk,
            );
            iters += chunk;
            if last.elapsed() >= Duration::from_millis(60) {
                last = Instant::now();
                emit(
                    tx,
                    BenchStage::CpuSingle,
                    (overall.elapsed().as_secs_f64() / total_secs).min(0.98) as f32,
                );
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
            let seed = 0x1234_5678_9abc_def0u64
                ^ ((round as u64) << 48)
                ^ ((i as u64) << 16);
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
                emit(
                    tx,
                    BenchStage::CpuMulti,
                    (overall.elapsed().as_secs_f64() / total_secs).min(0.98) as f32,
                );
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

// ======================= Memory =======================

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
    // Warm up and fault pages in.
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
                c[i] = a[i]
                    .wrapping_mul(3)
                    .wrapping_add(b[i] ^ (i as u64).rotate_left(17));
            }
            std::hint::black_box(&c);
            passes += 1;
            if last.elapsed() >= Duration::from_millis(60) {
                last = Instant::now();
                emit(
                    tx,
                    BenchStage::MemBandwidth,
                    (overall.elapsed().as_secs_f64() / total_secs).min(0.98) as f32,
                );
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
                emit(
                    tx,
                    BenchStage::MemLatency,
                    (overall.elapsed().as_secs_f64() / total_secs).min(0.98) as f32,
                );
            }
        }
        let secs = start.elapsed().as_secs_f64().max(0.001);
        samples.push(secs * 1e9 / hops.max(1) as f64);
    }
    let ns = median(samples);
    emit(tx, BenchStage::MemLatency, 1.0);
    Ok(ns)
}

// ======================= Disk =======================

struct AlignedBuf {
    ptr: *mut u8,
    layout: Layout,
    len: usize,
}

impl AlignedBuf {
    fn new(len: usize) -> Result<Self, String> {
        let layout = Layout::from_size_align(len, 4096).map_err(|e| e.to_string())?;
        let ptr = unsafe { alloc_zeroed(layout) };
        if ptr.is_null() {
            return Err("内存分配失败".to_string());
        }
        Ok(Self { ptr, layout, len })
    }

    fn slice_mut(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

impl Drop for AlignedBuf {
    fn drop(&mut self) {
        unsafe {
            dealloc(self.ptr, self.layout);
        }
    }
}

struct TempGuard {
    path: PathBuf,
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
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

fn disk_test_path(letter: char) -> PathBuf {
    if let Ok(temp) = std::env::var("TEMP") {
        let b = temp.as_bytes();
        if b.len() >= 3 && b[1] == b':' && (b[0] as char).to_ascii_uppercase() == letter {
            return PathBuf::from(temp).join("FHLX_Bench_Temp.tmp");
        }
    }
    PathBuf::from(format!("{}:\\FHLX_Bench_Temp.tmp", letter))
}

fn bench_disk(tx: &Sender<BenchEvent>, drive: &str) -> Result<DiskResult, String> {
    let letter = drive
        .chars()
        .find(|c| c.is_ascii_alphabetic())
        .ok_or_else(|| "无效的测试磁盘盘符".to_string())?
        .to_ascii_uppercase();
    let root = format!("{}:\\", letter);
    let path = disk_test_path(letter);
    let _guard = TempGuard { path: path.clone() };

    let mut file = match OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .custom_flags(FILE_FLAG_NO_BUFFERING)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) => OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .map_err(|_| format!("无法在 {} 创建测试文件（{}）：{}", root, path.display(), e))?,
    };

    let mut buf = AlignedBuf::new(DISK_CHUNK)?;
    for (i, b) in buf.slice_mut().iter_mut().enumerate() {
        *b = (i as u8).wrapping_mul(31).wrapping_add(7);
    }

    let chunks = (DISK_FILE_SIZE / DISK_CHUNK as u64).max(1);

    // Sequential write
    emit(tx, BenchStage::DiskSeqWrite, 0.0);
    file.seek(SeekFrom::Start(0)).map_err(|e| format!("磁盘定位失败：{}", e))?;
    let start = Instant::now();
    let mut last = Instant::now();
    for i in 0..chunks {
        file.write_all(buf.slice_mut())
            .map_err(|e| format!("磁盘顺序写失败：{}", e))?;
        if last.elapsed() >= Duration::from_millis(60) || i + 1 == chunks {
            last = Instant::now();
            let prog = (i + 1) as f32 / chunks as f32;
            emit(tx, BenchStage::DiskSeqWrite, prog.min(0.98));
        }
    }
    let _ = file.flush();
    file.sync_all().map_err(|e| format!("磁盘写入落盘失败：{}", e))?;
    let secs = start.elapsed().as_secs_f64().max(0.001);
    let seq_write_mbs = DISK_FILE_SIZE as f64 / secs / (1024.0 * 1024.0);
    emit(tx, BenchStage::DiskSeqWrite, 1.0);

    // Sequential read
    emit(tx, BenchStage::DiskSeqRead, 0.0);
    file.seek(SeekFrom::Start(0)).map_err(|e| format!("磁盘定位失败：{}", e))?;
    let start = Instant::now();
    let mut last = Instant::now();
    for i in 0..chunks {
        file.read_exact(buf.slice_mut())
            .map_err(|e| format!("磁盘顺序读失败：{}", e))?;
        if last.elapsed() >= Duration::from_millis(60) || i + 1 == chunks {
            last = Instant::now();
            let prog = (i + 1) as f32 / chunks as f32;
            emit(tx, BenchStage::DiskSeqRead, prog.min(0.98));
        }
    }
    std::hint::black_box(buf.slice_mut()[0]);
    let secs = start.elapsed().as_secs_f64().max(0.001);
    let seq_read_mbs = DISK_FILE_SIZE as f64 / secs / (1024.0 * 1024.0);
    emit(tx, BenchStage::DiskSeqRead, 1.0);

    let blocks = (DISK_FILE_SIZE / DISK_BLOCK as u64).max(1);
    let mut rng = 0x1234_5678_9abc_def1u64;

    // Random 4K read
    emit(tx, BenchStage::DiskRandRead, 0.0);
    let max_ops = 50_000u64;
    let time_cap = Duration::from_millis(1500);
    let start = Instant::now();
    let mut last = Instant::now();
    let mut done = 0u64;
    for i in 0..max_ops {
        let off = (next_rand(&mut rng) % blocks) * DISK_BLOCK as u64;
        file.seek(SeekFrom::Start(off)).map_err(|e| format!("磁盘定位失败：{}", e))?;
        file.read_exact(&mut buf.slice_mut()[..DISK_BLOCK])
            .map_err(|e| format!("磁盘随机读失败：{}", e))?;
        done += 1;
        let elapsed = start.elapsed();
        if last.elapsed() >= Duration::from_millis(60) || i + 1 == max_ops {
            last = Instant::now();
            let prog = if i + 1 == max_ops {
                0.98
            } else {
                (elapsed.as_secs_f32() / time_cap.as_secs_f32()).min(0.98)
            };
            emit(tx, BenchStage::DiskRandRead, prog);
        }
        if elapsed >= time_cap {
            break;
        }
    }
    let secs = start.elapsed().as_secs_f64().max(0.001);
    let rand_read_iops = done as f64 / secs;
    emit(tx, BenchStage::DiskRandRead, 1.0);

    // Random 4K write
    emit(tx, BenchStage::DiskRandWrite, 0.0);
    let max_ops = 20_000u64;
    let start = Instant::now();
    let mut last = Instant::now();
    let mut done = 0u64;
    for i in 0..max_ops {
        let off = (next_rand(&mut rng) % blocks) * DISK_BLOCK as u64;
        file.seek(SeekFrom::Start(off)).map_err(|e| format!("磁盘定位失败：{}", e))?;
        file.write_all(&buf.slice_mut()[..DISK_BLOCK])
            .map_err(|e| format!("磁盘随机写失败：{}", e))?;
        done += 1;
        let elapsed = start.elapsed();
        if last.elapsed() >= Duration::from_millis(60) || i + 1 == max_ops {
            last = Instant::now();
            let prog = if i + 1 == max_ops {
                0.98
            } else {
                (elapsed.as_secs_f32() / time_cap.as_secs_f32()).min(0.98)
            };
            emit(tx, BenchStage::DiskRandWrite, prog);
        }
        if elapsed >= time_cap {
            break;
        }
    }
    let _ = file.sync_all();
    let secs = start.elapsed().as_secs_f64().max(0.001);
    let rand_write_iops = done as f64 / secs;
    emit(tx, BenchStage::DiskRandWrite, 1.0);

    Ok(DiskResult {
        seq_read_mbs,
        seq_write_mbs,
        rand_read_iops,
        rand_write_iops,
    })
}

// ======================= GPU (Direct3D 11 Compute) =======================

const GPU_THREAD_GROUP: u32 = 256;
const GPU_COMP_GROUPS: u32 = 1024;
const GPU_COMP_THREADS: u32 = GPU_COMP_GROUPS * GPU_THREAD_GROUP;
const GPU_COMP_ITERS: u64 = 1024;
const GPU_COMP_CHAINS: u64 = 4;
const GPU_COMP_FLOPS_PER_DISPATCH: f64 = GPU_COMP_THREADS as f64
    * GPU_COMP_ITERS as f64
    * GPU_COMP_CHAINS as f64
    * 4.0
    * 2.0;
const GPU_MEM_ELEMS: u32 = 12 * 1024 * 1024;
const GPU_MEM_GROUPS: u32 = GPU_MEM_ELEMS / GPU_THREAD_GROUP;
const GPU_BUDGET: Duration = Duration::from_millis(900);

const GPU_CORE_SHADER: &str = r#"
RWStructuredBuffer<float4> Out : register(u0);

[numthreads(256, 1, 1)]
void CSMain(uint3 id : SV_DispatchThreadID)
{
    float4 a = float4(1.000001f, 0.999999f, 1.000002f, 0.999998f);
    float4 b = float4(0.9999995f, 1.0000005f, 0.9999992f, 1.0000008f);
    float4 c0 = a + float4((float)(id.x & 255) * 1e-6f, 0.0f, 0.0f, 0.0f);
    float4 c1 = c0 + float4(0.0f, 1e-6f, 0.0f, 0.0f);
    float4 c2 = c0 + float4(0.0f, 0.0f, 1e-6f, 0.0f);
    float4 c3 = c0 + float4(0.0f, 0.0f, 0.0f, 1e-6f);
    [loop]
    for (uint i = 0; i < 1024; i++)
    {
        c0 = mad(c0, b, a);
        c1 = mad(c1, b, a);
        c2 = mad(c2, b, a);
        c3 = mad(c3, b, a);
    }
    Out[id.x] = c0 + c1 + c2 + c3;
}
"#;

const GPU_MEM_SHADER: &str = r#"
StructuredBuffer<float4> Src : register(t0);
RWStructuredBuffer<float4> Dst : register(u0);

[numthreads(256, 1, 1)]
void CSMain(uint3 id : SV_DispatchThreadID)
{
    uint i = id.x;
    Dst[i] = mad(Src[i], 1.0000001f, 0.0000001f);
}
"#;

struct GpuResult {
    name: String,
    gflops: f64,
    mem_gbps: f64,
    note: Option<String>,
}

struct ComCleanup(Vec<*mut c_void>);

impl ComCleanup {
    fn new() -> Self {
        Self(Vec::new())
    }

    fn track<T>(&mut self, p: *mut T) -> *mut T {
        if !p.is_null() {
            self.0.push(p as *mut c_void);
        }
        p
    }
}

impl Drop for ComCleanup {
    fn drop(&mut self) {
        for p in self.0.drain(..).rev() {
            unsafe {
                (*(p as *mut IUnknown)).Release();
            }
        }
    }
}

type D3dCompileFn = unsafe extern "system" fn(
    *const c_void,
    usize,
    *const i8,
    *const c_void,
    *mut c_void,
    *const i8,
    *const i8,
    u32,
    u32,
    *mut *mut ID3DBlob,
    *mut *mut ID3DBlob,
) -> i32;

fn hr_ok(hr: HRESULT, what: &str) -> Result<(), String> {
    if hr >= 0 {
        Ok(())
    } else {
        Err(format!("{}失败（0x{:08X}）", what, hr as u32))
    }
}

fn bench_gpu(tx: &Sender<BenchEvent>) -> Result<GpuResult, String> {
    emit(tx, BenchStage::GpuCore, 0.0);
    unsafe { bench_gpu_inner(tx) }
}

unsafe fn compile_compute(src: &str) -> Result<Vec<u8>, String> {
    let dll_name = win::wide("d3dcompiler_47.dll");
    let dll = win::LoadLibraryW(dll_name.as_ptr());
    if dll.is_null() {
        return Err("无法加载 d3dcompiler_47.dll".to_string());
    }
    let proc = win::GetProcAddress(dll, b"D3DCompile\0".as_ptr());
    if proc.is_null() {
        win::FreeLibrary(dll);
        return Err("无法解析 D3DCompile".to_string());
    }
    let compile: D3dCompileFn = std::mem::transmute(proc);
    let mut code: *mut ID3DBlob = null_mut();
    let mut errors: *mut ID3DBlob = null_mut();
    let hr = compile(
        src.as_ptr() as *const c_void,
        src.len(),
        b"gpu_bench.hlsl\0".as_ptr() as *const i8,
        null(),
        null_mut(),
        b"CSMain\0".as_ptr() as *const i8,
        b"cs_5_0\0".as_ptr() as *const i8,
        0x8000,
        0,
        &mut code,
        &mut errors,
    );
    let result = if hr < 0 || code.is_null() {
        let mut msg = format!("着色器编译失败（0x{:08X}）", hr as u32);
        if !errors.is_null() {
            let p = (*errors).GetBufferPointer() as *const u8;
            let n = (*errors).GetBufferSize();
            if !p.is_null() && n > 0 {
                let bytes = std::slice::from_raw_parts(p, n);
                let text = String::from_utf8_lossy(bytes);
                let text = text.trim();
                if !text.is_empty() {
                    msg = format!("着色器编译失败：{}", text);
                }
            }
        }
        Err(msg)
    } else {
        let p = (*code).GetBufferPointer() as *const u8;
        let n = (*code).GetBufferSize();
        Ok(std::slice::from_raw_parts(p, n).to_vec())
    };
    if !code.is_null() {
        (*code).Release();
    }
    if !errors.is_null() {
        (*errors).Release();
    }
    win::FreeLibrary(dll);
    result
}

unsafe fn create_device(
    cleanup: &mut ComCleanup,
) -> Result<(*mut ID3D11Device, *mut ID3D11DeviceContext), String> {
    let levels = [D3D_FEATURE_LEVEL_11_0];
    let mut device: *mut ID3D11Device = null_mut();
    let mut context: *mut ID3D11DeviceContext = null_mut();
    let mut feature_level = 0u32;
    let hr = D3D11CreateDevice(
        null_mut(),
        D3D_DRIVER_TYPE_HARDWARE,
        null_mut(),
        0,
        levels.as_ptr(),
        levels.len() as u32,
        D3D11_SDK_VERSION,
        &mut device,
        &mut feature_level,
        &mut context,
    );
    if hr < 0 || device.is_null() || context.is_null() {
        if !device.is_null() {
            (*device).Release();
        }
        if !context.is_null() {
            (*context).Release();
        }
        return Err(format!(
            "无法创建 Direct3D 11 硬件设备（0x{:08X}）",
            hr as u32
        ));
    }
    cleanup.track(device);
    cleanup.track(context);
    Ok((device, context))
}

unsafe fn adapter_name(device: *mut ID3D11Device) -> String {
    let mut dxgi: *mut IDXGIDevice = null_mut();
    let hr = (*device).QueryInterface(
        &IID_IDXGIDevice,
        &mut dxgi as *mut _ as *mut *mut c_void,
    );
    if hr < 0 || dxgi.is_null() {
        return String::new();
    }
    let mut adapter: *mut IDXGIAdapter = null_mut();
    let hr2 = (*dxgi).GetAdapter(&mut adapter);
    (*dxgi).Release();
    if hr2 < 0 || adapter.is_null() {
        return String::new();
    }
    let mut desc: DXGI_ADAPTER_DESC = std::mem::zeroed();
    let hr3 = (*adapter).GetDesc(&mut desc);
    (*adapter).Release();
    if hr3 < 0 {
        return String::new();
    }
    let end = desc
        .Description
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(desc.Description.len());
    String::from_utf16_lossy(&desc.Description[..end])
        .trim()
        .to_string()
}

unsafe fn make_gpu_buffer(
    device: *mut ID3D11Device,
    bytes: u32,
    bind: u32,
    misc: u32,
    stride: u32,
    init: *const c_void,
) -> Result<*mut ID3D11Buffer, String> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind,
        CPUAccessFlags: 0,
        MiscFlags: misc,
        StructureByteStride: stride,
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: init,
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    };
    let init_ptr = if init.is_null() {
        null()
    } else {
        &data as *const _
    };
    let mut buf: *mut ID3D11Buffer = null_mut();
    hr_ok(
        (*device).CreateBuffer(&desc, init_ptr, &mut buf),
        "创建 GPU 缓冲区",
    )?;
    Ok(buf)
}

unsafe fn make_staging(device: *mut ID3D11Device) -> Result<*mut ID3D11Buffer, String> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: 16,
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut buf: *mut ID3D11Buffer = null_mut();
    hr_ok(
        (*device).CreateBuffer(&desc, null(), &mut buf),
        "创建同步缓冲区",
    )?;
    Ok(buf)
}

unsafe fn make_uav(
    device: *mut ID3D11Device,
    buf: *mut ID3D11Buffer,
    count: u32,
) -> Result<*mut ID3D11UnorderedAccessView, String> {
    let mut desc: D3D11_UNORDERED_ACCESS_VIEW_DESC = std::mem::zeroed();
    desc.Format = DXGI_FORMAT_UNKNOWN;
    desc.ViewDimension = D3D11_UAV_DIMENSION_BUFFER;
    let b = desc.u.Buffer_mut();
    b.FirstElement = 0;
    b.NumElements = count;
    b.Flags = 0;
    let mut view: *mut ID3D11UnorderedAccessView = null_mut();
    hr_ok(
        (*device).CreateUnorderedAccessView(
            buf as *mut ID3D11Resource,
            &desc,
            &mut view,
        ),
        "创建 GPU 无序访问视图",
    )?;
    Ok(view)
}

unsafe fn make_srv(
    device: *mut ID3D11Device,
    buf: *mut ID3D11Buffer,
    count: u32,
) -> Result<*mut ID3D11ShaderResourceView, String> {
    let mut desc: D3D11_SHADER_RESOURCE_VIEW_DESC = std::mem::zeroed();
    desc.Format = DXGI_FORMAT_UNKNOWN;
    desc.ViewDimension = D3D11_SRV_DIMENSION_BUFFER;
    let b = desc.u.Buffer_mut();
    *b.u1.FirstElement_mut() = 0;
    *b.u2.NumElements_mut() = count;
    let mut view: *mut ID3D11ShaderResourceView = null_mut();
    hr_ok(
        (*device).CreateShaderResourceView(
            buf as *mut ID3D11Resource,
            &desc,
            &mut view,
        ),
        "创建 GPU 资源视图",
    )?;
    Ok(view)
}

unsafe fn make_compute_shader(
    device: *mut ID3D11Device,
    code: &[u8],
) -> Result<*mut ID3D11ComputeShader, String> {
    let mut shader: *mut ID3D11ComputeShader = null_mut();
    hr_ok(
        (*device).CreateComputeShader(
            code.as_ptr() as *const c_void,
            code.len(),
            null_mut(),
            &mut shader,
        ),
        "创建 GPU 计算着色器",
    )?;
    Ok(shader)
}

unsafe fn gpu_sync(
    ctx: *mut ID3D11DeviceContext,
    src: *mut ID3D11Buffer,
    staging: *mut ID3D11Buffer,
) -> Result<(), String> {
    let bx = D3D11_BOX {
        left: 0,
        top: 0,
        front: 0,
        right: 16,
        bottom: 1,
        back: 1,
    };
    (*ctx).CopySubresourceRegion(
        staging as *mut ID3D11Resource,
        0,
        0,
        0,
        0,
        src as *mut ID3D11Resource,
        0,
        &bx,
    );
    let mut mapped: D3D11_MAPPED_SUBRESOURCE = std::mem::zeroed();
    hr_ok(
        (*ctx).Map(
            staging as *mut ID3D11Resource,
            0,
            D3D11_MAP_READ,
            0,
            &mut mapped,
        ),
        "等待 GPU 完成",
    )?;
    (*ctx).Unmap(staging as *mut ID3D11Resource, 0);
    Ok(())
}

unsafe fn bench_gpu_inner(tx: &Sender<BenchEvent>) -> Result<GpuResult, String> {
    let core_code = compile_compute(GPU_CORE_SHADER)?;
    let mem_code = compile_compute(GPU_MEM_SHADER)?;

    let mut cleanup = ComCleanup::new();
    let (device, ctx) = create_device(&mut cleanup)?;
    let raw_name = adapter_name(device);
    let name = if raw_name.is_empty() {
        "未知显卡".to_string()
    } else {
        raw_name
    };

    // ---- FP32 FMA throughput ----
    emit(tx, BenchStage::GpuCore, 0.0);
    let cs_core = cleanup.track(make_compute_shader(device, &core_code)?);
    let comp_bytes = GPU_COMP_THREADS * 16;
    let out_buf = cleanup.track(make_gpu_buffer(
        device,
        comp_bytes,
        D3D11_BIND_UNORDERED_ACCESS,
        D3D11_RESOURCE_MISC_BUFFER_STRUCTURED,
        16,
        null(),
    )?);
    let out_uav = cleanup.track(make_uav(device, out_buf, GPU_COMP_THREADS)?);
    let staging = cleanup.track(make_staging(device)?);

    (*ctx).CSSetShader(cs_core, null(), 0);
    (*ctx).CSSetUnorderedAccessViews(0, 1, &out_uav, null());
    for _ in 0..2 {
        (*ctx).Dispatch(GPU_COMP_GROUPS, 1, 1);
        gpu_sync(ctx, out_buf, staging)?;
    }
    let cal_start = Instant::now();
    (*ctx).Dispatch(GPU_COMP_GROUPS, 1, 1);
    gpu_sync(ctx, out_buf, staging)?;
    let per_dispatch = cal_start.elapsed().as_secs_f64().max(1e-6);
    let batch = ((Duration::from_millis(80).as_secs_f64() / per_dispatch).ceil() as u64)
        .clamp(1, 256) as u32;

    let gpu_total_secs = GPU_BUDGET.as_secs_f64() * GPU_ROUNDS as f64;
    let overall = Instant::now();
    let mut last = Instant::now();
    let mut core_samples = Vec::with_capacity(GPU_ROUNDS);
    for _ in 0..GPU_ROUNDS {
        let start = Instant::now();
        let mut dispatches = 0u64;
        while start.elapsed() < GPU_BUDGET {
            for _ in 0..batch {
                (*ctx).Dispatch(GPU_COMP_GROUPS, 1, 1);
            }
            gpu_sync(ctx, out_buf, staging)?;
            dispatches += batch as u64;
            if last.elapsed() >= Duration::from_millis(60) {
                last = Instant::now();
                emit(
                    tx,
                    BenchStage::GpuCore,
                    (overall.elapsed().as_secs_f64() / gpu_total_secs).min(0.98) as f32,
                );
            }
        }
        let secs = start.elapsed().as_secs_f64().max(0.001);
        core_samples.push(dispatches as f64 * GPU_COMP_FLOPS_PER_DISPATCH / secs / 1e9);
    }
    let gflops = median(core_samples);
    let null_uav: *mut ID3D11UnorderedAccessView = null_mut();
    (*ctx).CSSetUnorderedAccessViews(0, 1, &null_uav, null());
    emit(tx, BenchStage::GpuCore, 1.0);

    // ---- VRAM bandwidth ----
    emit(tx, BenchStage::GpuMem, 0.0);
    let cs_mem = cleanup.track(make_compute_shader(device, &mem_code)?);
    let mut init_data = vec![0u32; GPU_MEM_ELEMS as usize * 4];
    let mut state = 0x1234_5678u32;
    for v in init_data.iter_mut() {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        *v = (state & 0x007f_ffff) | 0x3f00_0000;
    }
    let mem_bytes = GPU_MEM_ELEMS * 16;
    let src_buf = cleanup.track(make_gpu_buffer(
        device,
        mem_bytes,
        D3D11_BIND_SHADER_RESOURCE,
        D3D11_RESOURCE_MISC_BUFFER_STRUCTURED,
        16,
        init_data.as_ptr() as *const c_void,
    )?);
    drop(init_data);
    let dst_buf = cleanup.track(make_gpu_buffer(
        device,
        mem_bytes,
        D3D11_BIND_UNORDERED_ACCESS,
        D3D11_RESOURCE_MISC_BUFFER_STRUCTURED,
        16,
        null(),
    )?);
    let src_srv = cleanup.track(make_srv(device, src_buf, GPU_MEM_ELEMS)?);
    let dst_uav = cleanup.track(make_uav(device, dst_buf, GPU_MEM_ELEMS)?);

    (*ctx).CSSetShader(cs_mem, null(), 0);
    (*ctx).CSSetShaderResources(0, 1, &src_srv);
    (*ctx).CSSetUnorderedAccessViews(0, 1, &dst_uav, null());
    for _ in 0..2 {
        (*ctx).Dispatch(GPU_MEM_GROUPS, 1, 1);
        gpu_sync(ctx, dst_buf, staging)?;
    }
    let cal_start = Instant::now();
    (*ctx).Dispatch(GPU_MEM_GROUPS, 1, 1);
    gpu_sync(ctx, dst_buf, staging)?;
    let per_dispatch = cal_start.elapsed().as_secs_f64().max(1e-6);
    let batch = ((Duration::from_millis(80).as_secs_f64() / per_dispatch).ceil() as u64)
        .clamp(1, 512) as u32;

    let overall = Instant::now();
    let mut last = Instant::now();
    let mut mem_samples = Vec::with_capacity(GPU_ROUNDS);
    for _ in 0..GPU_ROUNDS {
        let start = Instant::now();
        let mut dispatches = 0u64;
        while start.elapsed() < GPU_BUDGET {
            for _ in 0..batch {
                (*ctx).Dispatch(GPU_MEM_GROUPS, 1, 1);
            }
            gpu_sync(ctx, dst_buf, staging)?;
            dispatches += batch as u64;
            if last.elapsed() >= Duration::from_millis(60) {
                last = Instant::now();
                emit(
                    tx,
                    BenchStage::GpuMem,
                    (overall.elapsed().as_secs_f64() / gpu_total_secs).min(0.98) as f32,
                );
            }
        }
        let secs = start.elapsed().as_secs_f64().max(0.001);
        let bytes = dispatches as f64 * GPU_MEM_ELEMS as f64 * 16.0 * 2.0;
        mem_samples.push(bytes / secs / 1e9);
    }
    let mem_gbps = median(mem_samples);

    let null_srv: *mut ID3D11ShaderResourceView = null_mut();
    (*ctx).CSSetShaderResources(0, 1, &null_srv);
    (*ctx).CSSetUnorderedAccessViews(0, 1, &null_uav, null());
    (*ctx).CSSetShader(null_mut(), null(), 0);
    (*ctx).Flush();
    emit(tx, BenchStage::GpuMem, 1.0);

    Ok(GpuResult {
        name,
        gflops,
        mem_gbps,
        note: None,
    })
}

// ======================= Helpers & history =======================

pub fn fixed_drives() -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let mask = GetLogicalDrives();
        for i in 2..26u32 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = (b'A' + i as u8) as char;
            let root = format!("{}:\\", letter);
            if GetDriveTypeW(win::wide(&root).as_ptr()) == 3 {
                out.push(format!("{}:", letter));
            }
        }
    }
    let sys = std::env::var("SystemDrive").unwrap_or_default().to_uppercase();
    if let Some(pos) = out.iter().position(|d| *d == sys) {
        out.remove(pos);
        out.insert(0, sys);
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

#[link(name = "kernel32")]
extern "system" {
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
}
