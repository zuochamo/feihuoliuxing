#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod bench;
#[cfg(target_os = "linux")]
#[path = "linux/bench.rs"]
mod bench;
mod config;
mod curve;
#[cfg(windows)]
mod hw;
#[cfg(target_os = "linux")]
#[path = "linux/hw/mod.rs"]
mod hw;
#[cfg(windows)]
mod junk;
#[cfg(target_os = "linux")]
#[path = "linux/junk.rs"]
mod junk;
mod model;
#[cfg(windows)]
mod ring0;
#[cfg(target_os = "linux")]
#[path = "linux/ring0.rs"]
mod ring0;
#[cfg(windows)]
mod store;
#[cfg(target_os = "linux")]
#[path = "linux/store.rs"]
mod store;
#[cfg(windows)]
mod startup;
#[cfg(target_os = "linux")]
#[path = "linux/startup.rs"]
mod startup;
#[cfg(windows)]
mod sysinfo;
#[cfg(target_os = "linux")]
#[path = "linux/sysinfo.rs"]
mod sysinfo;
mod theme;
#[cfg(windows)]
mod tray;
#[cfg(target_os = "linux")]
#[path = "linux/tray.rs"]
mod tray;
mod ui;
#[cfg(windows)]
mod uninstall;
#[cfg(target_os = "linux")]
#[path = "linux/uninstall.rs"]
mod uninstall;
#[cfg(windows)]
mod update;
#[cfg(target_os = "linux")]
#[path = "linux/update.rs"]
mod update;
mod wallpaper;
#[cfg(windows)]
mod win;
#[cfg(target_os = "linux")]
#[path = "linux/win.rs"]
mod win;

use eframe::egui;
use std::sync::Arc;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let no_elevate = args.iter().any(|a| a == "--no-elevate");
    if let Some(pos) = args.iter().position(|a| a == "--probe") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "probe.txt".to_string());
        run_probe(&path);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--bench-probe") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "bench.txt".to_string());
        let drive = args.get(pos + 2).cloned().unwrap_or_else(|| "C:".to_string());
        run_bench_probe(&path, &drive);
        return;
    }

    if cfg!(windows) && !no_elevate && !win::is_elevated() {
        let exe = win::module_path();
        let params = args
            .iter()
            .skip(1)
            .filter(|a| a.as_str() != "--no-elevate")
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        if win::shell_execute("runas", &exe, &params, "", win::SW_SHOWNORMAL) {
            return;
        }
    }

    run_gui();
}

fn run_probe(path: &str) {
    let cfg = config::load();
    let mut handle = hw::spawn(cfg.RefreshMs, cfg.Fans.clone());
    let init = handle.init_rx.recv_timeout(std::time::Duration::from_secs(10));
    let mut snapshots = Vec::new();
    for _ in 0..2 {
        if let Ok(s) = handle.snap_rx.recv_timeout(std::time::Duration::from_secs(6)) {
            snapshots.push(s);
        }
    }
    let cpuz = handle.cpuz_rx.recv_timeout(std::time::Duration::from_secs(5)).ok();
    let mut gpuz = handle.gpuz_rx.recv_timeout(std::time::Duration::from_secs(5)).ok();
    let disks = handle.disk_rx.recv_timeout(std::time::Duration::from_secs(5)).ok();
    handle.shutdown();

    let mut out = String::new();
    match init {
        Ok(status) => {
            out.push_str(&format!(
                "InitStatus: elevated={} nct_found={} driver_error={:?}\n",
                status.elevated, status.nct_found, status.driver_error
            ));
        }
        Err(e) => out.push_str(&format!("InitStatus error: {:?}\n", e)),
    }
    let sys = sysinfo::collect();
    out.push_str(&format!(
        "System: name={} os={} arch={} logical={} memory={} runtime={}\n",
        sys.computer_name, sys.os, sys.architecture, sys.logical_processors, sys.total_memory, sys.runtime
    ));
    let sw = uninstall::scan_installed();
    out.push_str(&format!("\n=== Installed software ({}) ===\n", sw.len()));
    for a in sw.iter().take(80) {
        let cmd = uninstall::uninstall_command(a)
            .map(|c| c.display)
            .unwrap_or_else(|| "—".to_string());
        out.push_str(&format!(
            "{} | ver={} | pub={} | {} KB | {} | {}\n",
            a.name, a.version, a.publisher, a.size_kb, a.install_date, cmd
        ));
    }
    if let Ok(q) = std::env::var("FHLX_PROBE_RESIDUE") {
        if let Some(a) = sw.iter().find(|a| a.name.to_lowercase().contains(&q.to_lowercase())) {
            let rep = uninstall::scan_residues(a);
            out.push_str(&format!(
                "\n=== Residue sample: {} (still_installed={}, items={}) ===\n",
                rep.app_name,
                rep.still_installed,
                rep.items.len()
            ));
            for it in &rep.items {
                out.push_str(&format!(
                    "  [{}] {} | {} | strong={} sel={} | {} bytes\n",
                    it.kind, it.display, it.reason, it.strong, it.selected, it.size_bytes
                ));
            }
        }
    }
    if let Some(c) = &cpuz {
        out.push_str("\n=== CPU-Z data ===\n");
        out.push_str(&format!(
            "CPU: name={} codename={} tdp={} socket={} spec={} family={} model={} stepping={} ext_family={} ext_model={} cores={} threads={}\n",
            c.cpu.name, c.cpu.codename, c.cpu.tdp, c.cpu.socket, c.cpu.spec, c.cpu.family, c.cpu.model, c.cpu.stepping, c.cpu.ext_family, c.cpu.ext_model, c.cpu.cores, c.cpu.threads
        ));
        out.push_str(&format!(
            "CPU: instructions={} | l1d={} | l1i={} | l2={} | l3={}\n",
            c.cpu.instructions, c.cpu.l1_data, c.cpu.l1_inst, c.cpu.l2, c.cpu.l3
        ));
        out.push_str(&format!(
            "Mainboard: mfr={} product={} chipset={} lpcio={} bios_brand={} bios_ver={} bios_date={} bios_type={}\n",
            c.mainboard.manufacturer, c.mainboard.product, c.mainboard.chipset, c.mainboard.lpcio, c.mainboard.bios_brand, c.mainboard.bios_version, c.mainboard.bios_date, c.mainboard.bios_type
        ));
        out.push_str(&format!(
            "Memory: kind={} total={} channels={} freq={} timings={} slots={}\n",
            c.memory.kind, c.memory.total, c.memory.channels, c.memory.dram_freq, c.memory.timings, c.memory.slots
        ));
        for s in &c.spd {
            out.push_str(&format!(
                "SPD: slot={} populated={} size={} kind={} maxbw={} mfr={} part={} serial={} date={} ranks={} timings={} volt={}\n",
                s.slot, s.populated, s.module_size, s.kind, s.max_bandwidth, s.manufacturer, s.part_number, s.serial, s.prod_date, s.ranks, s.timings, s.voltage
            ));
        }
        out.push_str(&format!(
            "Graphics: name={} mfr={} driver={} date={} vram={}\n",
            c.graphics.name, c.graphics.manufacturer, c.graphics.driver_version, c.graphics.driver_date, c.graphics.vram
        ));
    } else {
        out.push_str("CPU-Z data: missing\n");
    }
    // Prefer the latest sample received while the snapshots were being collected.
    if let Ok(latest) = handle.gpuz_rx.try_recv() {
        gpuz = Some(latest);
    }
    if let Some(g) = &gpuz {
        out.push_str("\n=== GPU-Z data ===\n");
        let i = &g.info;
        out.push_str(&format!(
            "Name={} codename={} revision={} technology={} release={}\n",
            i.name, i.codename, i.revision, i.technology, i.release_date
        ));
        out.push_str(&format!(
            "BIOS={} device_id={} subvendor={} bus={}\n",
            i.bios_version, i.device_id, i.subvendor, i.bus_interface
        ));
        out.push_str(&format!(
            "Memory: type={} size={} gpu_clock={} mem_clock={}\n",
            i.memory_type, i.memory_size, i.gpu_clock, i.memory_clock
        ));
        out.push_str(&format!(
            "Driver: version={} date={} type={} provider={}\n",
            i.driver_version, i.driver_date, i.driver_type, i.driver_provider
        ));
        out.push_str(&format!("ADL: ok={} note={}\n", g.adl_ok, g.note));
        out.push_str(&format!("Sensors ({}):\n", g.sensors.len()));
        for s in &g.sensors {
            out.push_str(&format!(
                "  {} | {} | min={} | max={} | hist={}\n",
                s.label,
                s.value,
                s.min,
                s.max,
                s.history.len()
            ));
        }
    } else {
        out.push_str("GPU-Z data: missing\n");
    }
    match &disks {
        Some(list) => {
            out.push_str(&format!("\n=== Disk data ({}) ===\n", list.len()));
            for d in list {
                out.push_str(&format!(
                    "Disk {}: model={} serial={} firmware={} bus={} size={} bytes letters={} media={} health={:?} temp={:?} life={:?}\n",
                    d.index, d.model, d.serial, d.firmware, d.bus, d.size_bytes, d.letters, d.media, d.health, d.temperature, d.life_percent
                ));
                if let Some(n) = &d.note {
                    out.push_str(&format!("  note={}\n", n));
                }
                for (k, v) in &d.details {
                    out.push_str(&format!("  {} = {}\n", k, v));
                }
                for a in &d.smart {
                    out.push_str(&format!(
                        "  attr {:03} {} val={} worst={} thr={} raw={}\n",
                        a.id, a.name, a.value, a.worst, a.threshold, a.raw
                    ));
                }
            }
        }
        None => out.push_str("Disk data: missing\n"),
    }
    for (i, s) in snapshots.iter().enumerate() {
        out.push_str(&format!(
            "\n=== Snapshot {} @ {} (poll {:.1} ms, error={:?}) ===\n",
            i, s.timestamp, s.update_ms, s.error
        ));
        if let Some(l) = &s.live_cpu {
            out.push_str(&format!(
                "LiveCPU: speed={:?} mult={:?} bus={:?} vcore={:?}\n",
                l.core_speed_mhz, l.multiplier, l.bus_mhz, l.voltage
            ));
        }
        out.push_str(&format!("Temps ({}):\n", s.temps.len()));
        for t in &s.temps {
            out.push_str(&format!(
                "  {} | {} | {} | {:?}\n",
                t.id, t.name, t.hardware_name, t.value
            ));
        }
        out.push_str(&format!("Fan speeds ({}):\n", s.fans.len()));
        for f in &s.fans {
            out.push_str(&format!(
                "  {} | {} | {} | {:?}\n",
                f.id, f.name, f.hardware_name, f.value
            ));
        }
        out.push_str(&format!("Controls ({}):\n", s.controls.len()));
        for c in &s.controls {
            out.push_str(&format!(
                "  {} | {} | {} | out={:?} rpm={:?} warn={:?}\n",
                c.id, c.name, c.hardware_name, c.output_percent, c.paired_rpm, c.warning
            ));
        }
        out.push_str(&format!("Devices ({}):\n", s.devices.len()));
        for d in &s.devices {
            out.push_str(&format!(
                "  {} | {} | {} | {} | summary={:?} | extra={}\n",
                d.id, d.group, d.name, d.type_text, d.summary, d.extra_count
            ));
            for (k, v) in &d.key_readings {
                out.push_str(&format!("      {} = {}\n", k, v));
            }
        }
    }
    let _ = std::fs::write(path, out);
}

fn run_bench_probe(path: &str, drive: &str) {
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let rx = bench::spawn(bench::BenchEnv {
        cpu_name: "bench-probe".to_string(),
        cores,
        total_memory: crate::sysinfo::collect().total_memory,
        drive: drive.to_string(),
        disk_model: "bench-probe".to_string(),
    });
    let mut out = String::new();
    let mut last_stage = String::new();
    while let Ok(ev) = rx.recv() {
        match ev {
            bench::BenchEvent::Stage { stage, progress } => {
                if progress >= 1.0 {
                    let s = format!("{:?}", stage);
                    if s != last_stage {
                        out.push_str(&format!("done {}", s));
                        out.push('\n');
                        last_stage = s;
                    }
                }
            }
            bench::BenchEvent::Done(report) => {
                out.push_str(&format!("{:#?}\n", report));
                break;
            }
            bench::BenchEvent::Failed(err) => {
                out.push_str(&format!("Failed: {}\n", err));
                break;
            }
        }
    }
    let _ = std::fs::write(path, out);
}

fn build_icon() -> egui::IconData {
    egui::IconData {
        rgba: include_bytes!("../resources/icon_window.rgba").to_vec(),
        width: 128,
        height: 128,
    }
}

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn GetSystemMetrics(index: i32) -> i32;
}

fn screen_size() -> (f32, f32) {
    #[cfg(windows)]
    {
        let (sw, sh) = unsafe { (GetSystemMetrics(0), GetSystemMetrics(1)) };
        if sw > 0 && sh > 0 {
            return (sw as f32, sh as f32);
        }
    }
    #[cfg(target_os = "linux")]
    {
        // 从 DRM 读取当前显示器分辨率（如 1920x1080）。
        if let Ok(dir) = std::fs::read_dir("/sys/class/drm") {
            for e in dir.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if !name.contains('-') || !name.starts_with("card") {
                    continue;
                }
                if let Ok(text) = std::fs::read_to_string(e.path().join("modes")) {
                    for line in text.lines() {
                        let mut it = line.split('x');
                        if let (Some(w), Some(h)) = (
                            it.next().and_then(|v| v.parse::<f32>().ok()),
                            it.next().and_then(|v| v.parse::<f32>().ok()),
                        ) {
                            if w >= 1024.0 && h >= 600.0 {
                                return (w, h);
                            }
                        }
                    }
                }
            }
        }
    }
    (1920.0, 1080.0)
}

fn default_window_geometry() -> ([f32; 2], [f32; 2]) {
    let (sw, sh) = screen_size();
    let w = (sw * 0.84).clamp(1160.0, 1680.0).min(sw - 40.0).floor();
    let h = (sh * 0.88).clamp(720.0, 980.0).min(sh - 80.0).floor();
    let x = ((sw - w) / 2.0).floor().max(0.0);
    let y = ((sh - 40.0 - h) / 2.0).floor().max(0.0);
    ([w, h], [x, y])
}

fn run_gui() {
    let (inner, pos) = default_window_geometry();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("飞火流星")
            .with_inner_size(inner)
            .with_min_inner_size([1080.0, 700.0])
            .with_position(pos)
            .with_decorations(false)
            .with_icon(Arc::new(build_icon())),
        ..Default::default()
    };
    let _ = eframe::run_native(
        "飞火流星",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    );
}
