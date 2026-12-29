use crate::model::LiveCpu;
use crate::ring0::Ring0;
use crate::win::*;
use std::arch::x86_64::__cpuid_count;

#[derive(Clone, Default)]
pub struct CpuzData {
    pub cpu: CpuInfo,
    pub mainboard: MainboardInfo,
    pub memory: MemoryInfo,
    pub spd: Vec<SpdInfo>,
    pub graphics: GraphicsInfo,
}

#[derive(Clone, Default)]
pub struct CpuInfo {
    pub name: String,
    pub codename: String,
    pub tdp: String,
    pub socket: String,
    pub spec: String,
    pub family: String,
    pub model: String,
    pub stepping: String,
    pub ext_family: String,
    pub ext_model: String,
    pub instructions: String,
    pub cores: usize,
    pub threads: usize,
    pub l1_data: String,
    pub l1_inst: String,
    pub l2: String,
    pub l3: String,
}

#[derive(Clone, Default)]
pub struct MainboardInfo {
    pub manufacturer: String,
    pub product: String,
    pub chipset: String,
    pub lpcio: String,
    pub bios_brand: String,
    pub bios_version: String,
    pub bios_date: String,
    pub bios_type: String,
}

#[derive(Clone, Default)]
pub struct MemoryInfo {
    pub kind: String,
    pub total: String,
    pub channels: String,
    pub dram_freq: String,
    pub timings: String,
    pub slots: String,
}

#[derive(Clone, Default)]
pub struct SpdInfo {
    pub slot: String,
    pub populated: bool,
    pub module_size: String,
    pub kind: String,
    pub max_bandwidth: String,
    pub manufacturer: String,
    pub part_number: String,
    pub serial: String,
    pub prod_date: String,
    pub ranks: String,
    pub timings: String,
    pub voltage: String,
}

#[derive(Clone, Default)]
pub struct GraphicsInfo {
    pub name: String,
    pub manufacturer: String,
    pub driver_version: String,
    pub driver_date: String,
    pub vram: String,
    pub others: Vec<String>,
}

pub fn collect(r0: Option<&Ring0>, nct_name: Option<&str>, gpu_names: &[String]) -> CpuzData {
    let table = read_smbios();
    let strucs = parse_smbios(&table);

    let mut cpu = cpu_info();
    let mut smbios_socket = String::new();
    let mut smbios_cores = 0usize;
    let mut smbios_threads = 0usize;
    for s in strucs.iter().filter(|s| s.typ == 4) {
        let sock = s.string(s.u8(0x04));
        if smbios_socket.is_empty() {
            smbios_socket = sock;
        }
        if smbios_cores == 0 {
            smbios_cores = s.u8(0x23) as usize;
        }
        if smbios_threads == 0 {
            smbios_threads = if s.fmt.len() > 0x29 {
                s.u16(0x28) as usize
            } else {
                s.u8(0x25) as usize
            };
        }
        break;
    }
    if !smbios_socket.is_empty() && cpu.socket == "—" {
        cpu.socket = smbios_socket;
    }
    if cpu.cores == 0 {
        cpu.cores = smbios_cores;
    }
    if cpu.threads == 0 {
        cpu.threads = smbios_threads;
    }

    let mainboard = mainboard_info(&strucs, nct_name);
    let mut slots = mem_slots(&strucs);

    if let Some(ring) = r0 {
        let _lock = NamedMutex::acquire("Global\\Access_ISABUS.HTP.Method");
        if let Some(base) = smbus_base(ring) {
            let mut idx = 0u8;
            for slot in slots.iter_mut() {
                if slot.size_mb == 0 {
                    continue;
                }
                let addr = 0x50 + idx;
                idx = idx.saturating_add(1);
                if idx > 7 {
                    break;
                }
                if let Some(spd) = read_spd(ring, base, addr) {
                    decode_ddr4_spd(&spd, slot);
                }
            }
        }
    }

    let memory = memory_summary(&slots);
    let spd = build_spd_list(&slots);
    let graphics = graphics_info(gpu_names);

    CpuzData {
        cpu,
        mainboard,
        memory,
        spd,
        graphics,
    }
}

// ======================= Live CPU readings =======================

const MSR_HARDWARE_PSTATE_STATUS: u32 = 0xC001_0293;
const SMN_SVI: u32 = 0x0005_A000;
const PCI_CONTROL_REG: u8 = 0x60;

pub fn poll_live(r0: &Ring0, bus_mhz: Option<f32>) -> LiveCpu {
    let mut live = LiveCpu {
        bus_mhz,
        ..Default::default()
    };

    let mut pstate_voltage: Option<f64> = None;
    if let Some(ps) = r0.read_msr(MSR_HARDWARE_PSTATE_STATUS) {
        let eax = ps as u32;
        let dfs = ((eax >> 8) & 0x3F) as f64;
        let fid = (eax & 0xFF) as f64;
        if dfs > 0.0 {
            let mult = 2.0 * fid / dfs;
            if mult > 0.0 {
                live.multiplier = Some(mult as f32);
                if let Some(bus) = bus_mhz {
                    live.core_speed_mhz = Some((mult * bus as f64) as f32);
                }
            }
        }
        let vid = ((eax >> 14) & 0xFF) as f64;
        if vid > 0.0 {
            let v = 1.550 - 0.00625 * vid;
            if (0.4..=1.6).contains(&v) {
                pstate_voltage = Some(v);
            }
        }
    }

    let model = cpu_model();
    if let Some(lock) = NamedMutex::acquire("Global\\Access_PCI") {
        let smn = |addr: u32| -> u32 {
            r0.pci_write(0, PCI_CONTROL_REG, addr);
            r0.pci_read(0, PCI_CONTROL_REG + 4).unwrap_or(0xFFFF_FFFF)
        };
        let tfn = smn(SMN_SVI + 0x8);
        let plane0_off = match model {
            0x31 => SMN_SVI + 0x14,
            0x71 | 0x21 | 0x61 | 0x44 => SMN_SVI + 0x10,
            _ => SMN_SVI + 0xC,
        };
        let tel0 = smn(plane0_off);
        drop(lock);

        if tfn != 0 && tfn != 0xFFFF_FFFF && (tfn & 0x01) == 0 && tel0 != 0 && tel0 != 0xFFFF_FFFF {
            let vid = ((tel0 >> 16) & 0xFF) as f64;
            let v = 1.550 - 0.00625 * vid;
            if (0.4..=1.6).contains(&v) {
                live.voltage = Some(v as f32);
            }
        }
    }
    if live.voltage.is_none() {
        live.voltage = pstate_voltage.map(|v| v as f32);
    }

    live
}

// ======================= CPUID =======================

fn cpuid(leaf: u32, sub: u32) -> (u32, u32, u32, u32) {
    let r = unsafe { __cpuid_count(leaf, sub) };
    (r.eax, r.ebx, r.ecx, r.edx)
}

fn cpu_model() -> u32 {
    let l1 = cpuid(1, 0);
    (((l1.0 >> 16) & 0xF) << 4) | ((l1.0 >> 4) & 0xF)
}

fn cpu_info() -> CpuInfo {
    let max_basic = cpuid(0, 0).0;
    let ext_max = cpuid(0x8000_0000, 0).0;
    let l1 = cpuid(1, 0);
    let eax = l1.0;
    let stepping = eax & 0xF;
    let base_model = (eax >> 4) & 0xF;
    let base_family = (eax >> 8) & 0xF;
    let ext_model = (eax >> 16) & 0xF;
    let ext_family = (eax >> 20) & 0xFF;
    let family = base_family + ext_family;
    let model = (ext_model << 4) | base_model;

    let mut spec = String::new();
    if ext_max >= 0x8000_0004 {
        let mut bytes = Vec::with_capacity(48);
        for leaf in 0x8000_0002u32..=0x8000_0004 {
            let r = cpuid(leaf, 0);
            bytes.extend_from_slice(&r.0.to_le_bytes());
            bytes.extend_from_slice(&r.1.to_le_bytes());
            bytes.extend_from_slice(&r.2.to_le_bytes());
            bytes.extend_from_slice(&r.3.to_le_bytes());
        }
        spec = String::from_utf8_lossy(&bytes)
            .trim_matches(|c: char| c == '\0' || c == ' ')
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
    }
    if spec.is_empty() {
        spec = format!("{} Family {} Model {}", vendor_name(), family, model);
    }

    // Topology
    let l_e8 = if ext_max >= 0x8000_0008 {
        cpuid(0x8000_0008, 0)
    } else {
        (0, 0, 0, 0)
    };
    let nc = (l_e8.2 & 0xFF) as usize + 1;
    let l_e1e = if ext_max >= 0x8000_001E {
        cpuid(0x8000_001E, 0)
    } else {
        (0, 0, 0, 0)
    };
    let threads_per_core = (((l_e1e.1 >> 8) & 0xFF) as usize + 1).max(1);
    let logical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(nc);
    let threads = logical.max(1);
    let ht = (l1.3 & (1 << 28)) != 0;
    let cores = if ext_max >= 0x8000_001E && threads_per_core > 1 && threads_per_core <= threads {
        threads / threads_per_core
    } else if ht && threads > 1 {
        threads / 2
    } else {
        threads
    };

    // Instructions
    let l7 = if max_basic >= 7 {
        cpuid(7, 0)
    } else {
        (0, 0, 0, 0)
    };
    let ext1 = if ext_max >= 0x8000_0001 {
        cpuid(0x8000_0001, 0)
    } else {
        (0, 0, 0, 0)
    };
    let instructions = instructions_string(l1, l7, ext1);

    // Caches
    let (l1_data, l1_inst, l2, l3) = cache_strings(ext_max, threads);

    CpuInfo {
        name: spec.clone(),
        codename: codename(family, model).to_string(),
        tdp: tdp_from_name(&spec).to_string(),
        socket: "—".to_string(),
        spec,
        family: format!("{:X}h", base_family),
        model: format!("{:X}h", base_model),
        stepping: format!("{}", stepping),
        ext_family: if ext_family == 0 {
            "—".to_string()
        } else {
            format!("{:X}h", ext_family)
        },
        ext_model: if ext_model == 0 {
            "—".to_string()
        } else {
            format!("{:X}h", ext_model)
        },
        instructions,
        cores,
        threads,
        l1_data,
        l1_inst,
        l2,
        l3,
    }
}

fn vendor_name() -> String {
    let l0 = cpuid(0, 0);
    let mut b = Vec::with_capacity(12);
    b.extend_from_slice(&l0.1.to_le_bytes());
    b.extend_from_slice(&l0.3.to_le_bytes());
    b.extend_from_slice(&l0.2.to_le_bytes());
    String::from_utf8_lossy(&b).to_string()
}

fn instructions_string(
    l1: (u32, u32, u32, u32),
    l7: (u32, u32, u32, u32),
    ext1: (u32, u32, u32, u32),
) -> String {
    let mut out: Vec<&str> = Vec::new();
    let ecx = l1.2;
    let edx = l1.3;
    if edx & (1 << 23) != 0 {
        out.push("MMX");
    }
    if edx & (1 << 25) != 0 {
        out.push("SSE");
    }
    if edx & (1 << 26) != 0 {
        out.push("SSE2");
    }
    if ecx & (1 << 0) != 0 {
        out.push("SSE3");
    }
    if ecx & (1 << 9) != 0 {
        out.push("SSSE3");
    }
    if ecx & (1 << 19) != 0 {
        out.push("SSE4.1");
    }
    if ecx & (1 << 20) != 0 {
        out.push("SSE4.2");
    }
    if ext1.2 & (1 << 6) != 0 {
        out.push("SSE4A");
    }
    if ecx & (1 << 28) != 0 {
        out.push("AVX");
    }
    if l7.1 & (1 << 5) != 0 {
        out.push("AVX2");
    }
    if l7.1 & (1 << 16) != 0 {
        out.push("AVX-512F");
    }
    if ecx & (1 << 12) != 0 {
        out.push("FMA3");
    }
    if ext1.2 & (1 << 16) != 0 {
        out.push("FMA4");
    }
    if ext1.2 & (1 << 11) != 0 {
        out.push("XOP");
    }
    if ecx & (1 << 25) != 0 {
        out.push("AES");
    }
    if l7.1 & (1 << 29) != 0 {
        out.push("SHA");
    }
    if l7.1 & (1 << 3) != 0 {
        out.push("BMI1");
    }
    if l7.1 & (1 << 8) != 0 {
        out.push("BMI2");
    }
    if l7.1 & (1 << 19) != 0 {
        out.push("ADX");
    }
    if ecx & (1 << 30) != 0 {
        out.push("RDRAND");
    }
    if l7.1 & (1 << 18) != 0 {
        out.push("RDSEED");
    }
    if ext1.3 & (1 << 29) != 0 {
        out.push("x86-64");
    }
    if ext1.2 & (1 << 2) != 0 {
        out.push("AMD-V");
    }
    if out.is_empty() {
        "—".to_string()
    } else {
        out.join(", ")
    }
}

fn cache_strings(ext_max: u32, threads: usize) -> (String, String, String, String) {
    let mut l1d: Option<String> = None;
    let mut l1i: Option<String> = None;
    let mut l2: Option<String> = None;
    let mut l3: Option<String> = None;

    if ext_max >= 0x8000_001D {
        for sub in 0..16u32 {
            let r = cpuid(0x8000_001D, sub);
            let ctype = r.0 & 0x1F;
            if ctype == 0 {
                break;
            }
            let level = (r.0 >> 5) & 0x7;
            let sharing = (((r.0 >> 14) & 0xFFF) + 1) as usize;
            let line = (r.1 & 0xFFF) + 1;
            let parts = ((r.1 >> 12) & 0x3FF) + 1;
            let ways = ((r.1 >> 22) & 0x3FF) + 1;
            let sets = r.2 + 1;
            let size = ways as u64 * parts as u64 * line as u64 * sets as u64;
            let instances = (threads / sharing.max(1)).max(1);
            let text = format!("{} x {}", instances, fmt_cache_size(size));
            match (level, ctype) {
                (1, 1) => l1d = Some(text),
                (1, 2) => l1i = Some(text),
                (2, _) => l2 = Some(text),
                (3, _) => l3 = Some(text),
                _ => {}
            }
        }
    }

    if l1d.is_none() && l1i.is_none() && l2.is_none() && l3.is_none() && ext_max >= 0x80000005 {
        let l2_ = cpuid(0x8000_0005, 0);
        let l2_mb = (l2_.2 >> 16) & 0xFFFF;
        let l2_inst = l2_.2 & 0xFFFF;
        if l2_inst > 0 {
            l1i = Some(format!("{} x {} KB", threads, l2_inst));
        }
        if l2_mb > 0 {
            l1d = Some(format!("{} x {} KB", threads, l2_mb));
        }
    }

    (
        l1d.unwrap_or_else(|| "—".to_string()),
        l1i.unwrap_or_else(|| "—".to_string()),
        l2.unwrap_or_else(|| "—".to_string()),
        l3.unwrap_or_else(|| "—".to_string()),
    )
}

fn fmt_cache_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        let mb = bytes as f64 / (1024.0 * 1024.0);
        if (mb - mb.round()).abs() < 0.01 {
            format!("{} MB", mb.round() as u64)
        } else {
            format!("{:.1} MB", mb)
        }
    } else if bytes >= 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{} B", bytes)
    }
}

fn codename(family: u32, model: u32) -> &'static str {
    match (family, model) {
        (0x17, 0x01) => "Zen (Summit Ridge / Naples)",
        (0x17, 0x08) => "Zen+ (Pinnacle Ridge)",
        (0x17, 0x11) => "Zen (Raven Ridge)",
        (0x17, 0x18) => "Zen+ (Picasso / Raven 2)",
        (0x17, 0x20) => "Zen (Dali)",
        (0x17, 0x31) => "Zen 2 (Castle Peak / Rome)",
        (0x17, 0x60) => "Renoir",
        (0x17, 0x68) => "Lucienne",
        (0x17, 0x71) => "Matisse",
        (0x17, 0x90) => "Van Gogh",
        (0x17, 0xA0) => "Mendocino",
        (0x19, 0x00) => "Zen 2 (Rome)",
        (0x19, 0x01) => "Zen 3 (Milan)",
        (0x19, 0x11) => "Zen 4 (Genoa)",
        (0x19, 0x21) => "Zen 3 (Vermeer)",
        (0x19, 0x44) => "Zen 3+ (Rembrandt)",
        (0x19, 0x50) => "Zen 3 (Cezanne)",
        (0x19, 0x61) => "Zen 4 (Raphael)",
        (0x19, 0x74) => "Zen 4 (Phoenix)",
        (0x19, 0x75) => "Zen 4 (Hawk Point)",
        (0x1A, 0x44) => "Zen 5 (Granite Ridge)",
        (0x1A, 0x24) => "Zen 5 (Strix Point)",
        (0x06, 0x3C) => "Haswell",
        (0x06, 0x3F) => "Haswell-E",
        (0x06, 0x4E) => "Skylake-U",
        (0x06, 0x5E) => "Skylake",
        (0x06, 0x8E) => "Kaby Lake / Coffee Lake-U",
        (0x06, 0x9E) => "Kaby Lake / Coffee Lake",
        (0x06, 0xA5) => "Comet Lake",
        (0x06, 0xA7) => "Rocket Lake",
        (0x06, 0x97) => "Alder Lake",
        (0x06, 0x9A) => "Alder Lake-P",
        (0x06, 0xB7) => "Raptor Lake",
        (0x06, 0xBA) => "Raptor Lake-P",
        (0x06, 0xAA) => "Meteor Lake",
        _ => "—",
    }
}

fn tdp_from_name(name: &str) -> &'static str {
    let up = name.to_uppercase();
    if up.contains("RYZEN") {
        for m in [
            "4300GE", "4600GE", "4700GE", "4350GE", "4650GE", "4750GE", "5600GE", "5700GE", "8500GE",
            "8600GE", "8700GE",
        ] {
            if up.contains(m) {
                return "35 W";
            }
        }
        for m in [
            "4300G", "4350G", "4600G", "4650G", "4700G", "4750G", "5600G", "5700G", "5600GT", "5500GT",
            "8500G", "8600G", "8700G",
        ] {
            if up.contains(m) {
                return "65 W";
            }
        }
    }
    "—"
}

// ======================= SMBIOS =======================

struct SmbStruct<'a> {
    typ: u8,
    fmt: &'a [u8],
    strings: Vec<String>,
}

impl<'a> SmbStruct<'a> {
    fn string(&self, idx: u8) -> String {
        if idx == 0 {
            return String::new();
        }
        self.strings
            .get(idx as usize - 1)
            .cloned()
            .unwrap_or_default()
    }

    fn u8(&self, off: usize) -> u8 {
        self.fmt.get(off).copied().unwrap_or(0)
    }

    fn u16(&self, off: usize) -> u16 {
        match self.fmt.get(off..off + 2) {
            Some(b) => u16::from_le_bytes([b[0], b[1]]),
            None => 0,
        }
    }

    fn u32(&self, off: usize) -> u32 {
        match self.fmt.get(off..off + 4) {
            Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            None => 0,
        }
    }
}

fn read_smbios() -> Vec<u8> {
    unsafe {
        let provider = 0x5253_4D42u32; // 'RSMB'
        let size = GetSystemFirmwareTable(provider, 0, std::ptr::null_mut(), 0);
        if size < 8 {
            return Vec::new();
        }
        let mut buf = vec![0u8; size as usize];
        let n = GetSystemFirmwareTable(
            provider,
            0,
            buf.as_mut_ptr() as *mut std::ffi::c_void,
            size,
        );
        if n < 8 || n > size {
            return Vec::new();
        }
        buf.truncate(n as usize);
        let len = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
        let avail = buf.len().saturating_sub(8);
        let take = len.min(avail);
        buf[8..8 + take].to_vec()
    }
}

fn parse_smbios(table: &[u8]) -> Vec<SmbStruct<'_>> {
    let mut out = Vec::new();
    let mut off = 0usize;
    while off + 4 <= table.len() {
        let typ = table[off];
        let len = table[off + 1] as usize;
        if len < 4 || off + len > table.len() {
            break;
        }
        let mut q = off + len;
        while q + 1 < table.len() && !(table[q] == 0 && table[q + 1] == 0) {
            q += 1;
        }
        let str_end = q.min(table.len());
        let strings: Vec<String> = table[off + len..str_end]
            .split(|&b| b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).trim().to_string())
            .collect();
        let start = off;
        out.push(SmbStruct {
            typ,
            fmt: &table[start..start + len],
            strings,
        });
        off = if q + 2 <= table.len() { q + 2 } else { table.len() };
        if typ == 127 {
            break;
        }
    }
    out
}

// ======================= Mainboard =======================

fn mainboard_info(strucs: &[SmbStruct], nct_name: Option<&str>) -> MainboardInfo {
    let reg_key = "HARDWARE\\DESCRIPTION\\System\\BIOS";
    let reg = |name: &str| -> Option<String> {
        reg_read_string(HKEY_LOCAL_MACHINE, reg_key, name).filter(|s| !s.is_empty())
    };

    let smb_board_mfr = first_string(strucs, 2, 0x04);
    let smb_board_prod = first_string(strucs, 2, 0x05);
    let smb_bios_vendor = first_string(strucs, 0, 0x04);
    let smb_bios_ver = first_string(strucs, 0, 0x05);
    let smb_bios_date = first_string(strucs, 0, 0x08);

    let bios_type = strucs
        .iter()
        .find(|s| s.typ == 0)
        .map(|s| {
            if s.fmt.len() > 0x13 && (s.u8(0x13) & 0x08) != 0 {
                "UEFI".to_string()
            } else if s.fmt.len() > 0x12 {
                "Legacy BIOS".to_string()
            } else {
                "—".to_string()
            }
        })
        .unwrap_or_else(|| "—".to_string());

    let manufacturer = reg("BaseBoardManufacturer")
        .or_else(|| non_empty(smb_board_mfr))
        .unwrap_or_else(|| "—".to_string());
    let product = reg("BaseBoardProduct")
        .or_else(|| non_empty(smb_board_prod))
        .unwrap_or_else(|| "—".to_string());
    let bios_brand = reg("BIOSVendor")
        .or_else(|| non_empty(smb_bios_vendor))
        .unwrap_or_else(|| "—".to_string());
    let bios_version = reg("BIOSVersion")
        .or_else(|| non_empty(smb_bios_ver))
        .unwrap_or_else(|| "—".to_string());
    let bios_date = reg("BIOSReleaseDate")
        .or_else(|| non_empty(smb_bios_date))
        .unwrap_or_else(|| "—".to_string());

    MainboardInfo {
        chipset: chipset_from_board(&product),
        manufacturer,
        product,
        lpcio: nct_name.map(|s| s.to_string()).unwrap_or_else(|| "—".to_string()),
        bios_brand,
        bios_version,
        bios_date,
        bios_type,
    }
}

fn first_string(strucs: &[SmbStruct], typ: u8, off: usize) -> String {
    for s in strucs.iter().filter(|s| s.typ == typ) {
        let v = s.string(s.u8(off));
        if !v.is_empty() {
            return v;
        }
    }
    String::new()
}

fn non_empty(s: String) -> Option<String> {
    if s.trim().is_empty() {
        None
    } else {
        Some(s)
    }
}

fn chipset_from_board(board: &str) -> String {
    let up = board.to_uppercase();
    let table = [
        ("A520", "AMD A520"),
        ("B550", "AMD B550"),
        ("X570", "AMD X570"),
        ("A620", "AMD A620"),
        ("B650", "AMD B650"),
        ("X670", "AMD X670"),
        ("A320", "AMD A320"),
        ("B450", "AMD B450"),
        ("X470", "AMD X470"),
        ("B350", "AMD B350"),
        ("X370", "AMD X370"),
        ("B760", "Intel B760"),
        ("Z790", "Intel Z790"),
        ("Z690", "Intel Z690"),
        ("B660", "Intel B660"),
        ("H610", "Intel H610"),
    ];
    for (key, name) in table {
        if up.contains(key) {
            return name.to_string();
        }
    }
    "—".to_string()
}

// ======================= Memory =======================

#[derive(Clone, Default)]
struct MemSlot {
    locator: String,
    bank: String,
    manufacturer: String,
    part: String,
    serial: String,
    size_mb: u64,
    mem_type: u8,
    speed: u16,
    configured_speed: u16,
    data_width: u16,
    spd_ok: bool,
    spd_type: Option<u8>,
    max_speed_mts: Option<u32>,
    cl: Option<u32>,
    trcd: Option<u32>,
    trp: Option<u32>,
    tras: Option<u32>,
    spd_part: Option<String>,
    spd_serial_hex: Option<String>,
    prod_year: Option<u32>,
    prod_week: Option<u32>,
    ranks: Option<u32>,
}

fn mem_slots(strucs: &[SmbStruct]) -> Vec<MemSlot> {
    let mut out = Vec::new();
    for s in strucs.iter().filter(|s| s.typ == 17) {
        let size_raw = s.u16(0x0C);
        let size_mb: u64 = if size_raw == 0x7FFF {
            s.u32(0x1C) as u64
        } else if size_raw == 0xFFFF || size_raw == 0 {
            0
        } else {
            size_raw as u64
        };
        let configured = if s.fmt.len() > 0x21 { s.u16(0x20) } else { 0 };
        out.push(MemSlot {
            locator: s.string(s.u8(0x10)),
            bank: s.string(s.u8(0x11)),
            manufacturer: s.string(s.u8(0x17)),
            part: s.string(s.u8(0x1A)),
            serial: s.string(s.u8(0x18)),
            size_mb,
            mem_type: s.u8(0x12),
            speed: s.u16(0x15),
            configured_speed: configured,
            data_width: s.u16(0x0A),
            ..Default::default()
        });
    }
    out
}

fn mem_type_name(t: u8) -> &'static str {
    match t {
        0x14 => "DDR",
        0x15 => "DDR2",
        0x18 => "DDR3",
        0x1A => "DDR4",
        0x1B => "LPDDR",
        0x1C => "LPDDR2",
        0x1D => "LPDDR3",
        0x1E => "LPDDR4",
        0x1F => "LPDDR4X",
        0x22 => "DDR5",
        0x23 => "LPDDR5",
        0x20 => "HBM",
        0x21 => "HBM2",
        _ => "—",
    }
}

fn infer_channels(slots: &[MemSlot]) -> String {
    let populated: Vec<&MemSlot> = slots.iter().filter(|s| s.size_mb > 0).collect();
    if populated.len() <= 1 {
        return "单通道".to_string();
    }
    let mut chans: Vec<&str> = Vec::new();
    for s in &populated {
        let text = format!("{} {}", s.locator, s.bank).to_uppercase();
        let ch = if text.contains("CHANNEL A")
            || text.contains("CHANNEL_A")
            || text.contains("DIMM_A")
            || text.contains("DIMMA")
            || text.contains("DIMM A")
            || text.contains("CH A")
        {
            Some("A")
        } else if text.contains("CHANNEL B")
            || text.contains("CHANNEL_B")
            || text.contains("DIMM_B")
            || text.contains("DIMMB")
            || text.contains("DIMM B")
            || text.contains("CH B")
        {
            Some("B")
        } else {
            None
        };
        if let Some(c) = ch {
            if !chans.contains(&c) {
                chans.push(c);
            }
        }
    }
    if chans.len() >= 2 || populated.len() >= 2 {
        "双通道".to_string()
    } else {
        "单通道".to_string()
    }
}

fn memory_summary(slots: &[MemSlot]) -> MemoryInfo {
    let populated: Vec<&MemSlot> = slots.iter().filter(|s| s.size_mb > 0).collect();
    if populated.is_empty() {
        return MemoryInfo {
            kind: "—".to_string(),
            total: "—".to_string(),
            channels: "—".to_string(),
            dram_freq: "—".to_string(),
            timings: "—".to_string(),
            slots: format!("0 / {}", slots.len()),
        };
    }
    let total_mb: u64 = populated.iter().map(|s| s.size_mb).sum();
    let type_byte = populated.iter().map(|s| s.mem_type).max().unwrap_or(0);
    let kind = mem_type_name(type_byte).to_string();
    let total = if total_mb >= 1024 {
        format!(
            "{} MBytes ({:.1} GB)",
            total_mb,
            total_mb as f64 / 1024.0
        )
    } else {
        format!("{} MBytes", total_mb)
    };

    let mts = populated
        .iter()
        .filter_map(|s| {
            let v = if s.configured_speed > 0 {
                s.configured_speed
            } else {
                s.speed
            };
            if v > 0 {
                Some(v as u32)
            } else {
                s.max_speed_mts
            }
        })
        .max()
        .unwrap_or(0);
    let dram_freq = if mts > 0 {
        let mhz = mts as f64 / 2.0;
        let label = if kind.starts_with("DDR") || kind.starts_with("LPDDR") {
            format!("{}-{}", kind, mts)
        } else {
            format!("{} MT/s", mts)
        };
        format!("{:.1} MHz ({})", mhz, label)
    } else {
        "—".to_string()
    };

    let timings = populated
        .iter()
        .find_map(|s| match (s.cl, s.trcd, s.trp, s.tras) {
            (Some(cl), Some(rcd), Some(rp), Some(ras)) => {
                Some(format!("{}-{}-{}-{} (CL-tRCD-tRP-tRAS)", cl, rcd, rp, ras))
            }
            _ => None,
        })
        .unwrap_or_else(|| "—".to_string());

    MemoryInfo {
        kind,
        total,
        channels: infer_channels(slots),
        dram_freq,
        timings,
        slots: format!("{} / {}", populated.len(), slots.len()),
    }
}

fn build_spd_list(slots: &[MemSlot]) -> Vec<SpdInfo> {
    let mut out = Vec::new();
    for (i, s) in slots.iter().enumerate() {
        let slot_name = if s.bank.trim().is_empty() {
            if s.locator.is_empty() {
                format!("DIMM #{}", i + 1)
            } else {
                s.locator.clone()
            }
        } else if s.locator.trim().is_empty() {
            s.bank.clone()
        } else {
            format!("{} / {}", s.bank, s.locator)
        };
        if s.size_mb == 0 {
            out.push(SpdInfo {
                slot: slot_name,
                populated: false,
                kind: "空插槽".to_string(),
                ..Default::default()
            });
            continue;
        }
        let kind = match s.spd_type {
            Some(0x0C) => "DDR4",
            Some(0x0B) => "DDR3",
            Some(0x12) => "DDR5",
            _ => mem_type_name(s.mem_type),
        };
        let max_bw = match s.max_speed_mts {
            Some(m) => format!("{} {} ({} MHz)", kind, m, m / 2),
            None => {
                let v = if s.configured_speed > 0 {
                    s.configured_speed
                } else {
                    s.speed
                };
                if v > 0 {
                    format!("{} {} ({} MHz)", kind, v, v / 2)
                } else {
                    "—".to_string()
                }
            }
        };
        let manufacturer = if s.manufacturer.trim().is_empty() {
            "—".to_string()
        } else {
            s.manufacturer.clone()
        };
        let part = s
            .spd_part
            .clone()
            .filter(|p| !p.trim().is_empty())
            .or_else(|| non_empty(s.part.clone()))
            .unwrap_or_else(|| "—".to_string());
        let serial = non_empty(s.serial.clone())
            .or_else(|| s.spd_serial_hex.clone())
            .unwrap_or_else(|| "—".to_string());
        let prod_date = match (s.prod_year, s.prod_week) {
            (Some(y), Some(w)) => format!("{} 年第 {} 周", y, w),
            _ => "—".to_string(),
        };
        let ranks = match s.ranks {
            Some(r) => format!("{}R", r),
            None => "—".to_string(),
        };
        let timings = match (s.cl, s.trcd, s.trp, s.tras) {
            (Some(cl), Some(rcd), Some(rp), Some(ras)) => {
                format!("{}-{}-{}-{} (CL-tRCD-tRP-tRAS)", cl, rcd, rp, ras)
            }
            _ => "—".to_string(),
        };
        let voltage = match kind {
            "DDR4" => "1.20 V",
            "DDR5" => "1.10 V",
            "DDR3" => "1.50 V",
            _ => "—",
        };
        out.push(SpdInfo {
            slot: slot_name,
            populated: true,
            module_size: format!("{} MBytes", s.size_mb),
            kind: kind.to_string(),
            max_bandwidth: max_bw,
            manufacturer,
            part_number: part,
            serial,
            prod_date,
            ranks,
            timings,
            voltage: voltage.to_string(),
        });
    }
    out
}

fn decode_ddr4_spd(spd: &[u8; 512], slot: &mut MemSlot) {
    if spd[0] == 0 || spd[0] == 0xFF {
        return;
    }
    if spd[2] != 0x0C {
        return;
    }
    let tck_mtb = spd[18] as f64;
    if tck_mtb <= 0.0 {
        return;
    }
    let tck_ns = tck_mtb * 0.125;
    let mts = (2000.0 / tck_ns).round() as u32;
    if mts < 800 || mts > 6400 {
        return;
    }
    let mtb = |v: u16| v as f64 * 0.125;
    let cyc = |mtb_val: f64| -> u32 { (mtb_val / tck_ns).round().max(0.0) as u32 };

    slot.spd_ok = true;
    slot.spd_type = Some(spd[2]);
    slot.max_speed_mts = Some(mts);
    slot.cl = Some(cyc(mtb(spd[24] as u16)));
    slot.trcd = Some(cyc(mtb(spd[25] as u16)));
    slot.trp = Some(cyc(mtb(spd[26] as u16)));
    let tras_mtb = (spd[28] as u16) | (((spd[27] & 0x0F) as u16) << 8);
    slot.tras = Some(cyc(mtb(tras_mtb)));

    let ranks = (((spd[12] >> 3) & 0x07) as u32) + 1;
    slot.ranks = Some(ranks.min(4));

    let part_bytes = &spd[329..=348];
    let part = String::from_utf8_lossy(part_bytes)
        .trim_matches(|c: char| c == '\0' || c == ' ' || c == '\u{fffd}')
        .trim()
        .to_string();
    if !part.is_empty() {
        slot.spd_part = Some(part);
    }
    if spd[325] != 0 || spd[326] != 0 || spd[327] != 0 || spd[328] != 0 {
        let serial = u32::from_le_bytes([spd[325], spd[326], spd[327], spd[328]]);
        slot.spd_serial_hex = Some(format!("{:08X}", serial));
    }
    let year = 2000 + spd[323] as u32;
    let week = spd[324] as u32;
    if (2020..=2100).contains(&year) && (1..=53).contains(&week) {
        slot.prod_year = Some(year);
        slot.prod_week = Some(week);
    }
}

// ======================= SMBus / SPD =======================

fn smbus_base(r0: &Ring0) -> Option<u16> {
    // AMD FCH SMBus controller: PCI 00:14.0, base address register at config 0x90.
    let pci = 0x00A0u32;
    let id = r0.pci_read(pci, 0x00)?;
    let vendor = (id & 0xFFFF) as u16;
    if vendor != 0x1022 {
        return None;
    }
    let cfg = r0.pci_read(pci, 0x90)?;
    let mut cands: Vec<u16> = Vec::new();
    for mask in [0xFFE0u32, 0xFFF0u32, 0xFFFFu32] {
        let b = (cfg & mask) as u16;
        if b >= 0x0400 && b <= 0xFFE0 && !cands.contains(&b) {
            cands.push(b);
        }
    }
    if !cands.contains(&0x0B00) {
        cands.push(0x0B00);
    }
    for base in cands {
        if let Some(v) = smbus_read_byte(r0, base, 0x50, 0) {
            if v != 0xFF && v != 0x00 {
                return Some(base);
            }
        }
    }
    None
}

fn smbus_read_byte(r0: &Ring0, base: u16, addr7: u8, cmd: u8) -> Option<u8> {
    // Wait for host idle.
    let mut idle = false;
    for _ in 0..2000 {
        let sts = r0.io_read(base);
        if sts == 0xFF {
            return None;
        }
        if (sts & 0x01) == 0 {
            idle = true;
            break;
        }
    }
    if !idle {
        return None;
    }
    r0.io_write(base, 0xFF);
    r0.io_write(base + 3, cmd);
    r0.io_write(base + 4, (addr7 << 1) | 1);
    r0.io_write(base + 2, 0x08 | 0x40); // BYTE_DATA | START
    let mut sts = 0u8;
    let mut done = false;
    for _ in 0..8000 {
        sts = r0.io_read(base);
        if sts == 0xFF {
            return None;
        }
        if (sts & 0x01) == 0 {
            done = true;
            break;
        }
    }
    if !done {
        r0.io_write(base + 2, 0x02); // KILL
        r0.io_write(base, 0xFF);
        return None;
    }
    if (sts & 0x1C) != 0 {
        r0.io_write(base, 0xFF);
        return None;
    }
    let data = r0.io_read(base + 5);
    r0.io_write(base, 0xFF);
    Some(data)
}

// DDR4 SPD 页寄存器（SMBus 从地址 0x36，字节 0 选择页面）。
const SPD_PAGE_ADDR: u8 = 0x36;

fn smbus_write_byte(r0: &Ring0, base: u16, addr7: u8, cmd: u8, value: u8) -> bool {
    let mut idle = false;
    for _ in 0..2000 {
        let sts = r0.io_read(base);
        if sts == 0xFF {
            return false;
        }
        if (sts & 0x01) == 0 {
            idle = true;
            break;
        }
    }
    if !idle {
        return false;
    }
    r0.io_write(base, 0xFF);
    r0.io_write(base + 3, cmd);
    r0.io_write(base + 4, addr7 << 1);
    r0.io_write(base + 5, value);
    r0.io_write(base + 2, 0x08 | 0x40); // BYTE_DATA | START
    let mut sts = 0u8;
    let mut done = false;
    for _ in 0..8000 {
        sts = r0.io_read(base);
        if sts == 0xFF {
            return false;
        }
        if (sts & 0x01) == 0 {
            done = true;
            break;
        }
    }
    if !done {
        r0.io_write(base + 2, 0x02); // KILL
        r0.io_write(base, 0xFF);
        return false;
    }
    r0.io_write(base, 0xFF);
    (sts & 0x1C) == 0
}

fn read_spd(r0: &Ring0, base: u16, addr: u8) -> Option<[u8; 512]> {
    let b0 = smbus_read_byte(r0, base, addr, 0)?;
    let b2 = smbus_read_byte(r0, base, addr, 2)?;
    if b0 == 0xFF || b0 == 0x00 || !(b2 == 0x0C || b2 == 0x0B || b2 == 0x12) {
        return None;
    }
    let mut data = [0u8; 512];
    data[0] = b0;
    data[2] = b2;
    // 低 256 字节可直接按 8 位字节偏移读取。
    for i in 1..256usize {
        if i == 2 {
            continue;
        }
        data[i] = smbus_read_byte(r0, base, addr, i as u8)?;
    }
    // 高 256 字节必须先把 0x36 的页寄存器切到第 1 页才能读取；
    // 切换失败或数据校验不通过时保持为 0，由 SMBIOS 的型号 / 序列号兜底，
    // 避免展示错乱的内存条信息。
    if smbus_write_byte(r0, base, SPD_PAGE_ADDR, 0x00, 0x01) {
        let mut upper = [0u8; 256];
        let mut ok = true;
        for (i, slot) in upper.iter_mut().enumerate() {
            match smbus_read_byte(r0, base, addr, i as u8) {
                Some(v) => *slot = v,
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if ok && spd_upper_valid(&upper, &data[..256]) {
            data[256..].copy_from_slice(&upper);
        }
        let _ = smbus_write_byte(r0, base, SPD_PAGE_ADDR, 0x00, 0x00);
    }
    Some(data)
}

fn spd_upper_valid(upper: &[u8; 256], lower: &[u8]) -> bool {
    // 页切换无效时读回的仍是低 256 字节。
    if upper.iter().eq(lower.iter()) {
        return false;
    }
    // 型号字段（SPD 字节 329-348）必须全部是可打印 ASCII 或 0，且不能为空。
    let part = &upper[329 - 256..=348 - 256];
    let mut printable = 0usize;
    for &b in part {
        if b == 0 {
            continue;
        }
        if !(0x20..=0x7E).contains(&b) {
            return false;
        }
        printable += 1;
    }
    printable >= 2
}

// ======================= Graphics =======================

const DISPLAY_CLASS: &str = "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}";

fn graphics_info(gpu_names: &[String]) -> GraphicsInfo {
    let Some(name) = gpu_names
        .first()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    else {
        return GraphicsInfo {
            name: "未检测到显卡".to_string(),
            manufacturer: "—".to_string(),
            driver_version: "—".to_string(),
            driver_date: "—".to_string(),
            vram: "—".to_string(),
            others: Vec::new(),
        };
    };
    let lower = name.to_lowercase();
    let manufacturer = if lower.contains("amd") || lower.contains("radeon") || lower.contains("ati ") {
        "AMD"
    } else if lower.contains("nvidia") || lower.contains("geforce") || lower.contains("rtx") || lower.contains("gtx") {
        "NVIDIA"
    } else if lower.contains("intel") {
        "Intel"
    } else {
        "—"
    };
    let (ver, date, vram) = gpu_reg_info(name);
    let others: Vec<String> = gpu_names
        .iter()
        .skip(1)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != name)
        .collect();
    GraphicsInfo {
        name: name.to_string(),
        manufacturer: manufacturer.to_string(),
        driver_version: ver.unwrap_or_else(|| "—".to_string()),
        driver_date: date.map(|d| fmt_driver_date(&d)).unwrap_or_else(|| "—".to_string()),
        vram: vram.map(fmt_bytes).unwrap_or_else(|| "—".to_string()),
        others,
    }
}

fn gpu_reg_info(name: &str) -> (Option<String>, Option<String>, Option<u64>) {
    for sub in reg_enum_subkeys(HKEY_LOCAL_MACHINE, DISPLAY_CLASS) {
        if !sub.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let path = format!("{}\\{}", DISPLAY_CLASS, sub);
        if let Some(desc) = reg_read_string(HKEY_LOCAL_MACHINE, &path, "DriverDesc") {
            if desc.trim() == name {
                let ver = reg_read_string(HKEY_LOCAL_MACHINE, &path, "DriverVersion");
                let date = reg_read_string(HKEY_LOCAL_MACHINE, &path, "DriverDate");
                return (ver, date, read_vram(&path));
            }
        }
    }
    (None, None, None)
}

fn read_vram(path: &str) -> Option<u64> {
    for value in [
        "HardwareInformation.qwMemorySize",
        "HardwareInformation.MemorySize",
    ] {
        if let Some((bytes, _ty)) = reg_read_bytes(HKEY_LOCAL_MACHINE, path, value) {
            if bytes.len() >= 8 {
                return Some(u64::from_le_bytes(bytes[..8].try_into().ok()?));
            }
            if bytes.len() == 4 {
                return Some(u32::from_le_bytes(bytes[..4].try_into().ok()?) as u64);
            }
        }
    }
    None
}

fn fmt_bytes(b: u64) -> String {
    if b >= 1 << 30 {
        format!("{:.1} GB", b as f64 / (1u64 << 30) as f64)
    } else if b >= 1 << 20 {
        format!("{} MB", b >> 20)
    } else if b == 0 {
        "—".to_string()
    } else {
        format!("{} KB", b >> 10)
    }
}

fn fmt_driver_date(d: &str) -> String {
    let parts: Vec<&str> = d.split(|c| c == '-' || c == '/').collect();
    if parts.len() == 3 {
        if let (Ok(a), Ok(b), Ok(c)) = (
            parts[0].trim().parse::<u32>(),
            parts[1].trim().parse::<u32>(),
            parts[2].trim().parse::<u32>(),
        ) {
            let (m, day, y) = if parts[0].trim().len() <= 2 && parts[1].trim().len() <= 2 {
                (a, b, c)
            } else {
                (b, c, a)
            };
            if (1..=12).contains(&m) && (1..=31).contains(&day) && y >= 1990 {
                return format!("{:04}-{:02}-{:02}", y, m, day);
            }
        }
    }
    d.to_string()
}
