use crate::hw::{SensorDump, SType};
use crate::model::{fmt_0_1, Reading};
use crate::win::*;
use std::collections::BTreeMap;
use std::ffi::c_void;

pub const HW_ID: &str = "/gpu-amd/0";
pub const HW_GROUP: &str = "GPU";

const DISPLAY_CLASS: &str =
    "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}";
const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
const PDH_MORE_DATA: u32 = 0x8000_07D2;

type PdhOpenQueryW = unsafe extern "system" fn(*const u16, usize, *mut isize) -> u32;
type PdhAddEnglishCounterW = unsafe extern "system" fn(isize, *const u16, usize, *mut isize) -> u32;
type PdhCollectQueryData = unsafe extern "system" fn(isize) -> u32;
type PdhGetFormattedCounterArrayW = unsafe extern "system" fn(isize, u32, *mut u32, *mut u32, *mut c_void) -> u32;
type PdhCloseQuery = unsafe extern "system" fn(isize) -> u32;
type PdhRemoveCounter = unsafe extern "system" fn(isize) -> u32;

#[derive(Clone, Debug)]
pub struct GpuAdapter {
    pub name: String,
    pub vendor: u16,
    pub integrated: bool,
    pub vram: u64,
}

pub struct Gpu {
    pub name: String,
    type_text: String,
    funcs: Option<PdhFns>,
    query: isize,
    counter: isize,
}

struct PdhFns {
    collect: PdhCollectQueryData,
    get_array: PdhGetFormattedCounterArrayW,
    close_query: PdhCloseQuery,
    remove_counter: PdhRemoveCounter,
}

fn reg_vram(path: &str) -> u64 {
    for value in [
        "HardwareInformation.qwMemorySize",
        "HardwareInformation.MemorySize",
    ] {
        if let Some((bytes, _)) = reg_read_bytes(HKEY_LOCAL_MACHINE, path, value) {
            if bytes.len() >= 8 {
                let v = u64::from_le_bytes(bytes[..8].try_into().unwrap_or([0; 8]));
                if v > 0 {
                    return v;
                }
            } else if bytes.len() == 4 {
                let v = u32::from_le_bytes(bytes[..4].try_into().unwrap_or([0; 4])) as u64;
                if v > 0 {
                    return v;
                }
            }
        }
    }
    0
}

fn vendor_from_matching(matching: &str) -> u16 {
    let upper = matching.to_uppercase();
    if let Some(pos) = upper.find("VEN_") {
        let hex: String = upper[pos + 4..]
            .chars()
            .take_while(|c| c.is_ascii_hexdigit())
            .take(4)
            .collect();
        if hex.len() == 4 {
            if let Ok(v) = u16::from_str_radix(&hex, 16) {
                return v;
            }
        }
    }
    0
}

fn is_amd_integrated(lower: &str) -> bool {
    if lower.contains("rx ")
        || lower.contains("radeon pro")
        || lower.contains("radeon vii")
        || lower.contains("radeon hd")
        || lower.contains("firepro")
        || lower.contains("instinct")
    {
        return false;
    }
    lower.contains("graphics") || lower.contains("vega") || lower.ends_with('m')
}

fn is_intel_discrete(lower: &str) -> bool {
    if !lower.contains("arc") {
        return false;
    }
    let after = lower.split("arc").nth(1).unwrap_or("");
    let after = after.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
    let mut chars = after.chars();
    matches!((chars.next(), chars.next()), (Some(a), Some(b)) if a.is_ascii_alphabetic() && b.is_ascii_digit())
}

fn is_virtual_display(desc: &str, matching: &str, vendor: u16) -> bool {
    let lower = desc.to_lowercase();
    if lower.contains("microsoft basic")
        || lower.contains("basic display")
        || lower.contains("remote display")
        || lower.contains("virtual display")
        || lower.contains("indirect display")
        || lower.contains("idddriver")
    {
        return true;
    }
    // 只接受真实 PCI 显示设备，过滤远程桌面、虚拟显示器、屏幕共享驱动等。
    let m = matching.to_lowercase();
    if !m.starts_with("pci\\") || !m.contains("ven_") {
        return true;
    }
    matches!(vendor, 0x15AD | 0x1414 | 0x80EE | 0x1234 | 0x1B36 | 0x1AE0)
}

/// 枚举真实 PCI 显卡并按优先级排序：独立显卡优先于核显，同级别优先显存更大的显卡。
pub fn detect_adapters() -> Vec<GpuAdapter> {
    let mut out: Vec<GpuAdapter> = Vec::new();
    for sub in reg_enum_subkeys(HKEY_LOCAL_MACHINE, DISPLAY_CLASS) {
        if !sub.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let path = format!("{}\\{}", DISPLAY_CLASS, sub);
        let Some(desc) = reg_read_string(HKEY_LOCAL_MACHINE, &path, "DriverDesc") else {
            continue;
        };
        let name = desc.trim().to_string();
        if name.is_empty() {
            continue;
        }
        let matching = reg_read_string(HKEY_LOCAL_MACHINE, &path, "MatchingDeviceId")
            .or_else(|| reg_read_string(HKEY_LOCAL_MACHINE, &path, "PNPDeviceID"))
            .unwrap_or_default();
        let vendor = vendor_from_matching(&matching);
        if is_virtual_display(&name, &matching, vendor) {
            continue;
        }
        let lower = name.to_lowercase();
        let integrated = if vendor == 0x10DE
            || lower.contains("nvidia")
            || lower.contains("geforce")
            || lower.contains("rtx")
            || lower.contains("gtx")
            || lower.contains("quadro")
        {
            false
        } else if vendor == 0x1002
            || lower.contains("amd")
            || lower.contains("radeon")
            || lower.contains("ati ")
        {
            is_amd_integrated(&lower)
        } else if vendor == 0x8086 || lower.contains("intel") {
            !is_intel_discrete(&lower)
        } else {
            false
        };
        if out.iter().any(|a| a.name == name) {
            continue;
        }
        out.push(GpuAdapter {
            vram: reg_vram(&path),
            name,
            vendor,
            integrated,
        });
    }
    out.sort_by_key(|a| {
        let vendor_rank = match a.vendor {
            0x10DE => 0u8,
            0x1002 => 1,
            0x8086 => 2,
            _ => {
                let l = a.name.to_lowercase();
                if l.contains("nvidia") {
                    0
                } else if l.contains("amd") || l.contains("radeon") {
                    1
                } else if l.contains("intel") {
                    2
                } else {
                    3
                }
            }
        };
        (a.integrated, vendor_rank, std::cmp::Reverse(a.vram))
    });
    out
}

fn type_text_for(name: &str, integrated: bool, vendor: u16) -> String {
    let lower = name.to_lowercase();
    let brand = if vendor == 0x10DE
        || lower.contains("nvidia")
        || lower.contains("geforce")
        || lower.contains("rtx")
        || lower.contains("gtx")
        || lower.contains("quadro")
    {
        "NVIDIA"
    } else if vendor == 0x1002
        || lower.contains("amd")
        || lower.contains("radeon")
        || lower.contains("ati ")
    {
        "AMD"
    } else if vendor == 0x8086 || lower.contains("intel") {
        "Intel"
    } else {
        ""
    };
    if brand.is_empty() {
        "显卡".to_string()
    } else if integrated {
        format!("{} 核显", brand)
    } else {
        format!("{} 独立显卡", brand)
    }
}

impl Gpu {
    pub fn from_adapter(adapter: GpuAdapter) -> Gpu {
        let type_text = type_text_for(&adapter.name, adapter.integrated, adapter.vendor);
        let mut gpu = Gpu {
            name: adapter.name,
            type_text,
            funcs: None,
            query: 0,
            counter: 0,
        };
        gpu.init_pdh();
        gpu
    }

    pub fn type_text(&self) -> &str {
        &self.type_text
    }

    pub fn hw_id(&self) -> String {
        HW_ID.to_string()
    }

    fn init_pdh(&mut self) {
        unsafe {
            let lib = LoadLibraryW(wide("pdh.dll").as_ptr());
            if lib.is_null() {
                return;
            }
            let load = |name: &str| -> Option<*const c_void> {
                let mut cname = name.as_bytes().to_vec();
                cname.push(0);
                let p = GetProcAddress(lib, cname.as_ptr());
                if p.is_null() { None } else { Some(p) }
            };
            let (Some(open), Some(add), Some(collect), Some(get_array), Some(close), Some(remove)) = (
                load("PdhOpenQueryW"),
                load("PdhAddEnglishCounterW"),
                load("PdhCollectQueryData"),
                load("PdhGetFormattedCounterArrayW"),
                load("PdhCloseQuery"),
                load("PdhRemoveCounter"),
            ) else {
                return;
            };
            let open: unsafe extern "system" fn(*const u16, usize, *mut isize) -> u32 =
                std::mem::transmute(open);
            let add: PdhAddEnglishCounterW = std::mem::transmute(add);
            let mut query: isize = 0;
            if open(std::ptr::null(), 0, &mut query) != 0 || query == 0 {
                return;
            }
            let mut counter: isize = 0;
            let path = wide("\\GPU Engine(*)\\Utilization Percentage");
            if add(query, path.as_ptr(), 0, &mut counter) != 0 || counter == 0 {
                let close_query: PdhCloseQuery = std::mem::transmute(close);
                close_query(query);
                return;
            }
            let fns = PdhFns {
                collect: std::mem::transmute(collect),
                get_array: std::mem::transmute(get_array),
                close_query: std::mem::transmute(close),
                remove_counter: std::mem::transmute(remove),
            };
            (fns.collect)(query);
            self.funcs = Some(fns);
            self.query = query;
            self.counter = counter;
        }
    }

    pub fn update(&self) -> Vec<(Reading, SensorDump)> {
        let usage = self.read_usage();
        let mut result = Vec::new();
        let mut sorted: Vec<(String, f64)> = usage.into_iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        for (i, (name, value)) in sorted.into_iter().enumerate() {
            let idx = i + 2;
            let value = value.clamp(0.0, 100.0) as f32;
            let id = format!("{}/load/{}", HW_ID, idx);
            let display = format!("{} %", fmt_0_1(value));
            result.push((
                Reading {
                    id,
                    name: name.clone(),
                    hardware_name: self.name.clone(),
                    group: HW_GROUP.to_string(),
                    value: Some(value),
                },
                SensorDump {
                    stype: SType::Load,
                    name,
                    display,
                },
            ));
        }
        result
    }

    fn read_usage(&self) -> BTreeMap<String, f64> {
        let mut result = BTreeMap::new();
        let Some(fns) = &self.funcs else {
            return result;
        };
        unsafe {
            (fns.collect)(self.query);
            let mut buf_size: u32 = 0;
            let mut item_count: u32 = 0;
            let status = (fns.get_array)(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut buf_size,
                &mut item_count,
                std::ptr::null_mut(),
            );
            if status != PDH_MORE_DATA || buf_size == 0 || item_count == 0 {
                return result;
            }
            let mut buf = vec![0u8; buf_size as usize];
            let status = (fns.get_array)(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut buf_size,
                &mut item_count,
                buf.as_mut_ptr() as *mut c_void,
            );
            if status != 0 {
                return result;
            }

            // Per (luid, engine, engtype): sum over processes.
            let mut per_engine: BTreeMap<(String, String, String), f64> = BTreeMap::new();
            for i in 0..item_count as usize {
                let off = i * 24;
                if off + 24 > buf.len() {
                    break;
                }
                let name_ptr = usize::from_le_bytes(buf[off..off + 8].try_into().unwrap()) as *const u16;
                if name_ptr.is_null() {
                    continue;
                }
                let cstatus = u32::from_le_bytes(buf[off + 8..off + 12].try_into().unwrap());
                let value = f64::from_le_bytes(buf[off + 16..off + 24].try_into().unwrap());
                if cstatus != 0 && cstatus != 1 {
                    continue;
                }
                if !value.is_finite() {
                    continue;
                }
                let name = read_wide_ptr(name_ptr);
                if let Some((luid, eng, engtype)) = parse_instance(&name) {
                    *per_engine.entry((luid, eng, engtype)).or_insert(0.0) += value;
                }
            }

            // Per (luid, engtype): sum over engines, clamp to 100.
            let mut per_luid: BTreeMap<String, BTreeMap<String, f64>> = BTreeMap::new();
            for ((luid, _eng, engtype), value) in per_engine {
                let engine_total = value.clamp(0.0, 100.0);
                let entry = per_luid
                    .entry(luid)
                    .or_default()
                    .entry(engtype)
                    .or_insert(0.0);
                *entry = (*entry + engine_total).clamp(0.0, 100.0);
            }

            if per_luid.is_empty() {
                return result;
            }
            // Pick adapter LUID with highest total usage (prefer the discrete/integrated GPU over basic adapter).
            let best = per_luid
                .into_iter()
                .max_by(|a, b| {
                    let sa: f64 = a.1.values().sum();
                    let sb: f64 = b.1.values().sum();
                    sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|(_, v)| v)
                .unwrap_or_default();

            for (engtype, value) in best {
                let display = engine_type_display(&engtype);
                result.insert(display, value);
            }
        }
        result
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        if let Some(fns) = &self.funcs {
            unsafe {
                if self.counter != 0 {
                    (fns.remove_counter)(self.counter);
                }
                if self.query != 0 {
                    (fns.close_query)(self.query);
                }
            }
        }
    }
}

fn parse_instance(name: &str) -> Option<(String, String, String)> {
    let luid_pos = name.find("luid_")?;
    let rest = &name[luid_pos + 5..];
    let phys_pos = rest.find("_phys_")?;
    let luid = rest[..phys_pos].to_string();
    let eng_pos = name.find("_eng_")?;
    let eng_rest = &name[eng_pos + 5..];
    let eng_end = eng_rest.find("_engtype_")?;
    let eng = eng_rest[..eng_end].to_string();
    let engtype_start = eng_pos + 5 + eng_end + "_engtype_".len();
    let engtype = name[engtype_start..].trim().to_string();
    Some((luid, eng, engtype))
}

fn engine_type_display(t: &str) -> String {
    match t {
        "3D" => "D3D 3D".to_string(),
        "HighPriority3D" => "D3D High Priority 3D".to_string(),
        "Compute" => "D3D Compute".to_string(),
        "HighPriorityCompute" => "D3D High Priority Compute".to_string(),
        "VideoDecode" => "D3D Video Decode".to_string(),
        "VideoEncode" => "D3D Video Encode".to_string(),
        "VideoProcessing" => "D3D Video Processing".to_string(),
        "Copy" => "D3D Copy".to_string(),
        other => format!("D3D {}", other),
    }
}

fn read_wide_ptr(ptr: *const u16) -> String {
    unsafe {
        let mut len = 0usize;
        while len < 512 && *ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(ptr, len);
        String::from_utf16_lossy(slice)
    }
}

fn wide_raw(s: &str) -> Vec<u8> {
    let mut v: Vec<u8> = s.bytes().collect();
    v.push(0);
    v
}
