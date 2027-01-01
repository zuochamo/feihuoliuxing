use crate::bench::{self, BenchEvent, BenchReport, BenchStage};
use crate::config;
use crate::curve;
use crate::hw::cpuz::CpuzData;
use crate::hw::gpuz::GpuzData;
use crate::hw::smart::{fmt_bytes, DiskInfo, Health};
use crate::hw::{group_priority, HardwareHandle};
use crate::junk;
use crate::model::*;
use crate::sysinfo::{self, SystemInfo};
use crate::theme::{self, Palette};
use crate::store::{self, StoreEvent};
use crate::startup;
use crate::tray::{Tray, TrayEvent};
use crate::uninstall::{self, InstalledApp, ResidueReport};
use crate::update;
use crate::wallpaper;
use crate::win;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily,
    FontId, Frame, Layout, Margin, Pos2, Rect, Response, RichText, ScrollArea, Sense, Shape,
    Stroke, StrokeKind, TextEdit, Ui, Vec2, ViewportCommand,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Monitor,
    Fans,
    Hardware,
    Cpuz,
    Gpu,
    Disk,
    Bench,
    Store,
    Uninstall,
    Startup,
    Junk,
    Settings,
    Developer,
}

enum SwTask {
    Scan(ResidueReport),
    Clean(uninstall::CleanOutcome),
    Uninstall {
        result: Result<String, String>,
        report: Option<ResidueReport>,
    },
}

enum UpdateEvent {
    Checked(Result<Option<update::UpdateInfo>, String>),
    Prepared(Result<std::path::PathBuf, String>),
}

#[derive(Clone)]
enum SwConfirm {
    Uninstall(InstalledApp),
    Clean,
}

#[derive(Default)]
struct CurveState {
    drag: Option<usize>,
    hover: Option<usize>,
}

struct SourceOption {
    id: String,
    label: String,
}

pub struct App {
    cfg: AppConfig,
    dark: bool,
    palette: Palette,
    page: Page,
    snapshot: Option<Snapshot>,
    init: Option<InitStatus>,
    hw: HardwareHandle,
    dirty: bool,
    last_change: Option<Instant>,
    manual_edits: HashMap<String, String>,
    curve_states: HashMap<String, CurveState>,
    sysinfo: SystemInfo,
    icon: egui::TextureHandle,
    cpuz: Option<CpuzData>,
    cpuz_tab: usize,
    gpuz: Option<GpuzData>,
    gpuz_tab: usize,
    spd_slot: usize,
    disks: Option<Vec<DiskInfo>>,
    disk_sel: usize,
    wall_tex: Option<egui::TextureHandle>,
    wall_stats: (f32, f32, f32),
    wall_key: String,
    wall_thumbs: HashMap<String, egui::TextureHandle>,
    wall_thumb_path: String,
    wall_error: Option<String>,
    tray: Option<Tray>,
    hidden_to_tray: bool,
    force_quit: bool,
    auto_start: bool,
    auto_start_error: Option<String>,
    sw_list: Option<Vec<InstalledApp>>,
    sw_search: String,
    sw_selected: Option<String>,
    sw_sort: usize,
    sw_residue: Option<ResidueReport>,
    sw_task_rx: Option<std::sync::mpsc::Receiver<SwTask>>,
    list_scan_rx: Option<std::sync::mpsc::Receiver<Vec<InstalledApp>>>,
    list_scan_pending: bool,
    sw_busy: Option<String>,
    sw_confirm: Option<SwConfirm>,
    sw_notice: Option<(String, bool)>,
    store_apps: Vec<store::StoreApp>,
    store_search: String,
    store_cat: usize,
    store_installed: Option<Vec<InstalledApp>>,
    store_rx: Option<std::sync::mpsc::Receiver<StoreEvent>>,
    store_installing: Option<String>,
    store_task_text: Option<String>,
    store_task_progress: Option<f32>,
    store_notice: Option<(String, bool)>,
    store_updates: HashMap<String, store::UpgradeInfo>,
    store_update_rx: Option<std::sync::mpsc::Receiver<(u64, store::UpgradeCheck)>>,
    store_updates_checked: bool,
    store_update_supported: bool,
    store_update_gen: u64,
    /// 批量「全部更新」时等待更新的软件 id 队列。
    store_update_queue: Vec<String>,
    /// 本轮批量更新的软件总数（0 表示当前没有批量任务）。
    store_update_total: usize,
    /// 本轮批量更新失败的提示信息。
    store_update_failed: Vec<String>,
    startup_list: Option<Vec<startup::StartupItem>>,
    startup_notice: Option<(String, bool)>,
    startup_confirm: Option<startup::StartupItem>,
    junk_cats: Vec<junk::JunkCategory>,
    junk_scanned: bool,
    junk_rx: Option<std::sync::mpsc::Receiver<junk::JunkEvent>>,
    junk_busy: Option<String>,
    junk_progress: Option<f32>,
    junk_selected: [bool; 5],
    junk_notice: Option<(String, bool)>,
    junk_confirm: bool,
    bench_history: Vec<BenchReport>,
    bench_selected: usize,
    bench_drives: Vec<String>,
    bench_drive_sel: usize,
    bench_rx: Option<std::sync::mpsc::Receiver<BenchEvent>>,
    bench_stage: Option<BenchStage>,
    bench_stage_progress: [f32; 10],
    bench_started: Option<Instant>,
    bench_peak_temp: Option<f32>,
    bench_peak_fan: Option<f32>,
    bench_notice: Option<(String, bool)>,
    bench_clear_ask: bool,
    update_rx: Option<std::sync::mpsc::Receiver<UpdateEvent>>,
    update_info: Option<update::UpdateInfo>,
    update_busy: Option<String>,
    update_notice: Option<(String, bool)>,
    dev_notice: Option<(String, bool)>,
}

fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

fn bold(size: f32) -> FontId {
    FontId::new(size, bold_family())
}

fn reg(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

fn default_junk_selection() -> [bool; 5] {
    let mut selected = [false; 5];
    for kind in junk::ALL_KINDS {
        selected[kind.index()] = kind.default_selected();
    }
    selected
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut regular_loaded = false;
    let mut regular_candidates: Vec<&str> = vec![
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\msyh.ttf",
        "C:\\Windows\\Fonts\\simhei.ttf",
        "C:\\Windows\\Fonts\\simsun.ttc",
        "C:\\Windows\\Fonts\\Deng.ttf",
    ];
    let mut bold_candidates: Vec<&str> = vec![
        "C:\\Windows\\Fonts\\msyhbd.ttc",
        "C:\\Windows\\Fonts\\msyhbd.ttf",
        "C:\\Windows\\Fonts\\simhei.ttf",
    ];
    #[cfg(target_os = "linux")]
    {
        let linux_regular = [
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
            "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc",
        ];
        let linux_bold = [
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        ];
        regular_candidates.extend(linux_regular);
        bold_candidates.extend(linux_bold);
    }
    for path in regular_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("cjk".to_string(), Arc::new(FontData::from_owned(bytes)));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "cjk".to_string());
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .push("cjk".to_string());
            regular_loaded = true;
            break;
        }
    }
    let mut bold_list: Vec<String> = Vec::new();
    for path in bold_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("cjk_bold".to_string(), Arc::new(FontData::from_owned(bytes)));
            bold_list.push("cjk_bold".to_string());
            break;
        }
    }
    if regular_loaded {
        bold_list.push("cjk".to_string());
    }
    if let Some(prop) = fonts.families.get(&FontFamily::Proportional) {
        for f in prop {
            if !bold_list.contains(f) {
                bold_list.push(f.clone());
            }
        }
    }
    if bold_list.is_empty() {
        bold_list = fonts
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
    }
    fonts.families.insert(bold_family(), bold_list);
    ctx.set_fonts(fonts);
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_fonts(&cc.egui_ctx);
        let mut cfg = config::load();
        if std::env::args().any(|a| a == "--dev") {
            cfg.DeveloperMode = true;
        }
        let dark = cfg.Theme != "Light";
        let palette = Palette::for_theme(dark);
        theme::apply_visuals(&cc.egui_ctx, &palette);
        let hw = crate::hw::spawn(cfg.RefreshMs, cfg.Fans.clone());
        let sysinfo = sysinfo::collect();
        let icon = cc.egui_ctx.load_texture(
            "app_icon",
            egui::ColorImage::from_rgba_unmultiplied(
                [128, 128],
                include_bytes!("../resources/icon_window.rgba"),
            ),
            egui::TextureOptions {
                magnification: egui::TextureFilter::Linear,
                minification: egui::TextureFilter::Linear,
                wrap_mode: egui::TextureWrapMode::ClampToEdge,
                mipmap_mode: Some(egui::TextureFilter::Linear),
            },
        );
        let mut wall_thumbs = HashMap::new();
        for (id, _) in wallpaper::BUILTINS {
            let img = wallpaper::builtin_preview(id);
            let tex = cc
                .egui_ctx
                .load_texture(format!("wall_thumb_{}", id), img, egui::TextureOptions::LINEAR);
            wall_thumbs.insert((*id).to_string(), tex);
        }
        let mut tray = Tray::spawn(cc.egui_ctx.clone());
        if let Some(t) = &mut tray {
            t.set_icon(cfg.MinimizeToTray);
        }
        Self {
            cfg,
            dark,
            palette,
            page: Page::Monitor,
            snapshot: None,
            init: None,
            hw,
            dirty: false,
            last_change: None,
            manual_edits: HashMap::new(),
            curve_states: HashMap::new(),
            sysinfo,
            icon,
            cpuz: None,
            cpuz_tab: 0,
            gpuz: None,
            gpuz_tab: 0,
            spd_slot: 0,
            disks: None,
            disk_sel: 0,
            wall_tex: None,
            wall_stats: (0.0, 0.0, 0.0),
            wall_key: String::new(),
            wall_thumbs,
            wall_thumb_path: String::new(),
            wall_error: None,
            tray,
            hidden_to_tray: false,
            force_quit: false,
            auto_start: win::auto_start_enabled(),
            auto_start_error: None,
            sw_list: None,
            sw_search: String::new(),
            sw_selected: None,
            sw_sort: 0,
            sw_residue: None,
            sw_task_rx: None,
            list_scan_rx: None,
            list_scan_pending: false,
            sw_busy: None,
            sw_confirm: None,
            sw_notice: None,
            store_apps: store::catalog(),
            store_search: String::new(),
            store_cat: 0,
            store_installed: None,
            store_rx: None,
            store_installing: None,
            store_task_text: None,
            store_task_progress: None,
            store_notice: None,
            store_updates: HashMap::new(),
            store_update_rx: None,
            store_updates_checked: false,
            store_update_supported: true,
            store_update_gen: 0,
            store_update_queue: Vec::new(),
            store_update_total: 0,
            store_update_failed: Vec::new(),
            startup_list: None,
            startup_notice: None,
            startup_confirm: None,
            junk_cats: Vec::new(),
            junk_scanned: false,
            junk_rx: None,
            junk_busy: None,
            junk_progress: None,
            junk_selected: default_junk_selection(),
            junk_notice: None,
            junk_confirm: false,
            bench_history: bench::load_history(),
            bench_selected: 0,
            bench_drives: bench::fixed_drives(),
            bench_drive_sel: 0,
            bench_rx: None,
            bench_stage: None,
            bench_stage_progress: [0.0; 10],
            bench_started: None,
            bench_peak_temp: None,
            bench_peak_fan: None,
            bench_notice: None,
            bench_clear_ask: false,
            update_rx: None,
            update_info: None,
            update_busy: None,
            update_notice: None,
            dev_notice: None,
        }
    }

    fn tray_can_hide(&self) -> bool {
        self.cfg.MinimizeToTray && self.tray.is_some()
    }

    fn hide_to_tray(&mut self, ctx: &egui::Context) {
        if self.hidden_to_tray || !self.tray_can_hide() {
            return;
        }
        if let Some(t) = &mut self.tray {
            t.set_icon(true);
            t.hide_main();
        }
        if self.dirty {
            let _ = config::save(&self.cfg);
            self.dirty = false;
        }
        self.hidden_to_tray = true;
        let _ = ctx;
    }

    fn show_from_tray(&mut self, ctx: &egui::Context) {
        self.hidden_to_tray = false;
        if let Some(t) = &self.tray {
            t.show_main();
        }
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        ctx.request_repaint();
    }

    fn quit_app(&mut self, ctx: &egui::Context) {
        self.force_quit = true;
        if let Some(t) = &self.tray {
            t.request_quit();
        }
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
        self.last_change = Some(Instant::now());
    }

    fn on_fan_changed(&mut self) {
        self.hw.send_configs(&self.cfg.Fans);
        self.mark_dirty();
    }

    fn set_theme(&mut self, ctx: &egui::Context, dark: bool) {
        if self.dark == dark {
            return;
        }
        self.dark = dark;
        self.cfg.Theme = if dark { "Dark" } else { "Light" }.to_string();
        self.rebuild_palette(ctx);
        self.mark_dirty();
    }

    fn rebuild_palette(&mut self, ctx: &egui::Context) {
        let base = Palette::for_theme(self.dark);
        let desired = if self.wall_tex.is_some() {
            Palette::glass(
                &base,
                (self.cfg.GlassOpacity as f32 / 100.0).clamp(0.40, 1.0),
                self.wall_stats.0,
            )
        } else {
            base
        };
        if desired != self.palette {
            self.palette = desired;
            theme::apply_visuals(ctx, &desired);
        }
    }

    fn sync_wallpaper(&mut self, ctx: &egui::Context) {
        let key = wallpaper_key(&self.cfg);
        if key != self.wall_key {
            self.wall_key = key.clone();
            self.wall_tex = None;
            self.wall_error = None;
            self.wall_stats = (0.0, 0.0, 0.0);
            if let Some(path) = key.strip_prefix("custom|") {
                self.wall_thumb_path = path.to_string();
                match wallpaper::custom_image(path) {
                    Ok((disp, prev)) => {
                        self.wall_stats = wallpaper::luminance_stats(&disp);
                        self.wall_tex = Some(ctx.load_texture(
                            "wallpaper_custom",
                            disp,
                            egui::TextureOptions::LINEAR,
                        ));
                        self.wall_thumbs.insert(
                            "custom".to_string(),
                            ctx.load_texture(
                                "wall_thumb_custom",
                                prev,
                                egui::TextureOptions::LINEAR,
                            ),
                        );
                    }
                    Err(e) => {
                        self.wall_error = Some(e);
                    }
                }
            } else if !key.is_empty() {
                let disp = wallpaper::builtin_display(&key);
                self.wall_stats = wallpaper::luminance_stats(&disp);
                self.wall_tex = Some(ctx.load_texture(
                    format!("wallpaper_{}", key),
                    disp,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        let path = self.cfg.WallpaperPath.trim().to_string();
        if path != self.wall_thumb_path {
            self.wall_thumb_path = path.clone();
            if path.is_empty() {
                self.wall_thumbs.remove("custom");
            } else if let Ok((_, prev)) = wallpaper::custom_image(&path) {
                self.wall_thumbs.insert(
                    "custom".to_string(),
                    ctx.load_texture("wall_thumb_custom", prev, egui::TextureOptions::LINEAR),
                );
            }
        }
    }

    fn draw_wallpaper(&self, ctx: &egui::Context) {
        let Some(tex) = &self.wall_tex else {
            return;
        };
        let screen = ctx.screen_rect();
        let uv = wallpaper::cover_uv(tex.size_vec2(), screen.size());
        let painter = ctx.layer_painter(egui::LayerId::background());
        let o = (self.cfg.GlassOpacity as f32 / 100.0).clamp(0.40, 1.0);
        let (avg, hi, _) = self.wall_stats;
        if self.dark {
            // Compress bright wallpapers so light text stays readable through dark glass.
            let boost = (((hi - 0.45) / 0.50).clamp(0.0, 1.0))
                .max(((avg - 0.22) / 0.40).clamp(0.0, 1.0));
            let factor = 1.0 - boost * (0.38 + 0.22 * (1.0 - o));
            let t = (factor.clamp(0.0, 1.0) * 255.0).round() as u8;
            painter.image(tex.id(), screen, uv, Color32::from_rgb(t, t, t));
        } else {
            // 浅色主题直接显示壁纸：浅色玻璃面板本身已提供足够的文字对比度，
            // 若再叠加全屏白色蒙版会使深色壁纸被洗成白色甚至完全不可见。
            painter.image(tex.id(), screen, uv, Color32::WHITE);
        }
    }

    fn is_elevated(&self) -> bool {
        self.init.as_ref().map(|i| i.elevated).unwrap_or_else(win::is_elevated)
    }

    fn apply_snapshot(&mut self, snap: Snapshot) {
        let mut changed = false;
        for ctrl in &snap.controls {
            if !self.cfg.Fans.iter().any(|f| f.Id == ctrl.id) {
                let temp_source = pick_default_temp_source(&snap);
                let mut fan = FanConfig {
                    Id: ctrl.id.clone(),
                    Name: ctrl.name.clone(),
                    Mode: FanMode::Default,
                    ManualPercent: 50.0,
                    TempSource: temp_source,
                    CurvePoints: default_curve(),
                };
                config::normalize_fan(&mut fan);
                self.cfg.Fans.push(fan);
                changed = true;
            }
        }
        self.snapshot = Some(snap);
        if changed {
            self.hw.send_configs(&self.cfg.Fans);
            self.mark_dirty();
        }
    }

    fn valid_temp_count(&self) -> usize {
        self.snapshot
            .as_ref()
            .map(|s| s.temps.iter().filter(|t| t.value.is_some()).count())
            .unwrap_or(0)
    }

    fn sorted_temps(&self) -> Vec<Reading> {
        let mut list: Vec<Reading> = self
            .snapshot
            .as_ref()
            .map(|s| s.temps.clone())
            .unwrap_or_default();
        list.sort_by(|a, b| {
            (
                group_priority(&a.group),
                a.hardware_name.to_lowercase(),
                a.name.to_lowercase(),
                a.id.clone(),
            )
                .cmp(&(
                    group_priority(&b.group),
                    b.hardware_name.to_lowercase(),
                    b.name.to_lowercase(),
                    b.id.clone(),
                ))
        });
        list
    }

    fn sorted_fans(&self) -> Vec<Reading> {
        let mut list: Vec<Reading> = self
            .snapshot
            .as_ref()
            .map(|s| s.fans.clone())
            .unwrap_or_default();
        list.sort_by(|a, b| {
            (
                group_priority(&a.group),
                a.hardware_name.to_lowercase(),
                a.name.to_lowercase(),
                a.id.clone(),
            )
                .cmp(&(
                    group_priority(&b.group),
                    b.hardware_name.to_lowercase(),
                    b.name.to_lowercase(),
                    b.id.clone(),
                ))
        });
        list
    }

    fn hardware_access_text(&self) -> String {
        let Some(snap) = &self.snapshot else {
            return "正在检测…".to_string();
        };
        if let Some(err) = &snap.error {
            return format!("异常：{}", err);
        }
        if !self.is_elevated() && snap.controls.is_empty() {
            return if cfg!(windows) { "受限（未加载内核驱动）".to_string() } else { "受限（非 root 权限）".to_string() };
        }
        if !snap.temps.is_empty() || !snap.controls.is_empty() {
            return "正常".to_string();
        }
        "未获取到传感器".to_string()
    }

    fn build_temp_options(&self, fans: &[FanConfig]) -> Vec<SourceOption> {
        let mut opts = vec![SourceOption {
            id: MAX_TEMP_ID.to_string(),
            label: "全局最高温度（所有传感器）".to_string(),
        }];
        if let Some(snap) = &self.snapshot {
            let mut sorted: Vec<&Reading> = snap.temps.iter().filter(|t| t.value.is_some()).collect();
            sorted.sort_by(|a, b| {
                (
                    group_priority(&a.group),
                    a.hardware_name.to_lowercase(),
                    a.name.to_lowercase(),
                    a.id.clone(),
                )
                    .cmp(&(
                        group_priority(&b.group),
                        b.hardware_name.to_lowercase(),
                        b.name.to_lowercase(),
                        b.id.clone(),
                    ))
            });
            for t in sorted {
                opts.push(SourceOption {
                    id: t.id.clone(),
                    label: format!("{} · {}", t.hardware_name, t.name),
                });
            }
        }
        for f in fans {
            if !opts.iter().any(|o| o.id == f.TempSource) {
                opts.push(SourceOption {
                    id: f.TempSource.clone(),
                    label: format!("不可用 · {}", f.TempSource),
                });
            }
        }
        opts
    }

    // ======================= Title bar =======================

    fn render_titlebar(&mut self, ctx: &egui::Context) {
        let p = self.palette;
        let icon_id = self.icon.id();
        egui::TopBottomPanel::top("titlebar")
            .exact_height(44.0)
            .frame(Frame::new().fill(p.sidebar).inner_margin(Margin::same(0)))
            .show(ctx, |ui| {
                let full = Rect::from_min_size(ui.min_rect().min, Vec2::new(ui.available_width(), 44.0));
                let painter = ui.painter().clone();
                painter.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(full.left(), full.bottom() - 1.0),
                        Pos2::new(full.right(), full.bottom()),
                    ),
                    0,
                    p.border_soft,
                );

                // Logo
                let logo = Rect::from_min_size(Pos2::new(full.left() + 14.0, full.top() + 9.0), Vec2::splat(26.0));
                painter.image(
                    icon_id,
                    logo,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );

                let title_pos = Pos2::new(full.left() + 48.0, full.center().y);
                painter.text(title_pos, Align2::LEFT_CENTER, "飞火流星", bold(14.0), p.text);

                // Window buttons
                let bw = 46.0;
                let close_rect = Rect::from_min_size(Pos2::new(full.right() - bw, full.top()), Vec2::new(bw, 44.0));
                let max_rect = Rect::from_min_size(Pos2::new(full.right() - 2.0 * bw, full.top()), Vec2::new(bw, 44.0));
                let min_rect = Rect::from_min_size(Pos2::new(full.right() - 3.0 * bw, full.top()), Vec2::new(bw, 44.0));
                let theme_rect = Rect::from_min_size(Pos2::new(full.right() - 4.0 * bw, full.top()), Vec2::new(bw, 44.0));

                let close_resp = ui.interact(close_rect, ui.id().with("win_close"), Sense::click());
                let max_resp = ui.interact(max_rect, ui.id().with("win_max"), Sense::click());
                let min_resp = ui.interact(min_rect, ui.id().with("win_min"), Sense::click());
                let theme_resp = ui.interact(theme_rect, ui.id().with("win_theme"), Sense::click());

                let hovered_bg = p.window_btn_hover;
                if close_resp.hovered() {
                    painter.rect_filled(close_rect, 0, p.close_hover);
                } else if close_resp.hovered() || max_resp.hovered() || min_resp.hovered() || theme_resp.hovered() {
                    // painted per-button below
                }
                if max_resp.hovered() {
                    painter.rect_filled(max_rect, 0, hovered_bg);
                }
                if min_resp.hovered() {
                    painter.rect_filled(min_rect, 0, hovered_bg);
                }
                if theme_resp.hovered() {
                    painter.rect_filled(theme_rect, 0, hovered_bg);
                }

                // close icon
                {
                    let c = close_rect.center();
                    let col = if close_resp.hovered() { Color32::WHITE } else { p.text_secondary };
                    let s = 5.0;
                    painter.line_segment([Pos2::new(c.x - s, c.y - s), Pos2::new(c.x + s, c.y + s)], Stroke::new(1.3, col));
                    painter.line_segment([Pos2::new(c.x + s, c.y - s), Pos2::new(c.x - s, c.y + s)], Stroke::new(1.3, col));
                }
                // maximize icon
                {
                    let c = max_rect.center();
                    let col = if max_resp.hovered() { p.text } else { p.text_secondary };
                    let r = Rect::from_center_size(c, Vec2::splat(9.0));
                    painter.rect_stroke(r, CornerRadius::same(1), Stroke::new(1.2, col), StrokeKind::Inside);
                }
                // minimize icon
                {
                    let c = min_rect.center();
                    let col = if min_resp.hovered() { p.text } else { p.text_secondary };
                    painter.line_segment([Pos2::new(c.x - 5.0, c.y), Pos2::new(c.x + 5.0, c.y)], Stroke::new(1.3, col));
                }
                // theme icon
                {
                    let c = theme_rect.center();
                    let col = if theme_resp.hovered() { p.text } else { p.text_secondary };
                    if self.dark {
                        draw_sun(&painter, c, col);
                    } else {
                        let bg = if theme_resp.hovered() { hovered_bg } else { p.sidebar };
                        draw_moon(&painter, c, col, bg);
                    }
                }

                if close_resp.hovered() || max_resp.hovered() || min_resp.hovered() || theme_resp.hovered() {
                    ctx.set_cursor_icon(CursorIcon::PointingHand);
                }
                if close_resp.clicked() {
                    if self.tray_can_hide() {
                        self.hide_to_tray(ctx);
                    } else {
                        self.quit_app(ctx);
                    }
                }
                if max_resp.clicked() {
                    let maxed = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!maxed));
                }
                if min_resp.clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                }
                if theme_resp.clicked() {
                    let dark = self.dark;
                    self.set_theme(ctx, !dark);
                }

                // Drag / double-click region
                let drag_rect = Rect::from_min_max(full.min, Pos2::new(full.right() - 4.0 * bw, full.bottom()));
                let drag_resp = ui.interact(drag_rect, ui.id().with("title_drag"), Sense::click_and_drag());
                if drag_resp.drag_started() {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
                if drag_resp.double_clicked() {
                    let maxed = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!maxed));
                }
            });
    }

    // ======================= Sidebar =======================

    fn render_sidebar(&mut self, ctx: &egui::Context) {
        let p = self.palette;
        egui::SidePanel::left("sidebar")
            .exact_width(196.0)
            .resizable(false)
            .frame(Frame::new().fill(p.sidebar).inner_margin(Margin::same(0)))
            .show(ctx, |ui| {
                let full = Rect::from_min_size(ui.min_rect().min, Vec2::new(196.0, ui.available_height()));
                ui.painter().rect_filled(
                    Rect::from_min_max(Pos2::new(full.right() - 1.0, full.top()), Pos2::new(full.right(), full.bottom())),
                    0,
                    p.border_soft,
                );

                ui.add_space(14.0);

                let mut items: Vec<(Page, &str, u8)> = vec![
                    (Page::Monitor, "监控", 0),
                    (Page::Fans, "风扇控制", 1),
                    (Page::Hardware, "硬件信息", 2),
                    (Page::Cpuz, "硬件参数", 4),
                    (Page::Gpu, "显卡信息", 6),
                    (Page::Disk, "硬盘信息", 5),
                    (Page::Bench, "性能跑分", 8),
                    (Page::Store, "软件商店", 9),
                    (Page::Uninstall, "软件卸载", 7),
                    (Page::Startup, "开机启动", 10),
                    (Page::Junk, "垃圾清理", 11),
                    (Page::Settings, "设置", 3),
                ];
                if self.cfg.DeveloperMode {
                    items.push((Page::Developer, "开发者", 12));
                }
                let mut new_page: Option<Page> = None;
                ScrollArea::vertical()
                    .id_salt("sidebar_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for (page, label, icon) in items {
                            ui.horizontal(|ui| {
                                ui.add_space(10.0);
                                let (rect, resp) =
                                    ui.allocate_exact_size(Vec2::new(176.0, 38.0), Sense::click());
                                let selected = self.page == page;
                                let painter = ui.painter();
                                if selected {
                                    painter.rect_filled(rect, CornerRadius::same(4), p.selection);
                                    let bar = Rect::from_center_size(
                                        Pos2::new(rect.left() + 9.0, rect.center().y),
                                        Vec2::new(3.0, 18.0),
                                    );
                                    painter.rect_filled(bar, CornerRadius::same(2), p.accent);
                                } else if resp.hovered() {
                                    painter.rect_filled(rect, CornerRadius::same(4), p.surface_hover);
                                }
                                let fg = if selected {
                                    p.accent
                                } else if resp.hovered() {
                                    p.text
                                } else {
                                    p.text_secondary
                                };
                                let icon_c = Pos2::new(rect.left() + 26.0, rect.center().y);
                                match icon {
                                    0 => draw_icon_monitor(painter, icon_c, fg),
                                    1 => draw_icon_fan(painter, icon_c, fg),
                                    2 => draw_icon_chip(painter, icon_c, fg),
                                    3 => draw_icon_gear(painter, icon_c, fg),
                                    4 => draw_icon_specs(painter, icon_c, fg),
                                    5 => draw_icon_disk(painter, icon_c, fg),
                                    6 => draw_icon_gpu(painter, icon_c, fg),
                                    7 => draw_icon_uninstall(painter, icon_c, fg),
                                    8 => draw_icon_gauge(painter, icon_c, fg),
                                    9 => draw_icon_store(painter, icon_c, fg),
                                    10 => draw_icon_power(painter, icon_c, fg),
                                    11 => draw_icon_clean(painter, icon_c, fg),
                                    12 => draw_icon_dev(painter, icon_c, fg),
                                    _ => draw_icon_gpu(painter, icon_c, fg),
                                }
                                painter.text(
                                    Pos2::new(rect.left() + 44.0, rect.center().y),
                                    Align2::LEFT_CENTER,
                                    label,
                                    reg(13.0),
                                    fg,
                                );
                                if resp.hovered() {
                                    ctx.set_cursor_icon(CursorIcon::PointingHand);
                                }
                                if resp.clicked() {
                                    new_page = Some(page);
                                }
                            });
                            ui.add_space(2.0);
                        }
                    });
                if let Some(pg) = new_page {
                    if pg == Page::Store && self.page != Page::Store {
                        self.store_installed = None;
                    }
                    if pg == Page::Startup && self.page != Page::Startup {
                        self.startup_list = None;
                        self.startup_notice = None;
                        self.startup_confirm = None;
                    }
                    if pg == Page::Junk && self.page != Page::Junk {
                        self.junk_cats.clear();
                        self.junk_scanned = false;
                        self.junk_rx = None;
                        self.junk_busy = None;
                        self.junk_progress = None;
                        self.junk_selected = default_junk_selection();
                        self.junk_notice = None;
                        self.junk_confirm = false;
                    }
                    self.page = pg;
                }

            });
    }

    // ======================= Page header =======================

    fn render_header(&self, ui: &mut Ui, title: &str, subtitle: &str, right: &str) {
        let p = self.palette;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(title).font(bold(22.0)).color(p.text));
                ui.add_space(2.0);
                ui.label(RichText::new(subtitle).font(reg(12.0)).color(p.text_secondary));
            });
            ui.with_layout(Layout::right_to_left(Align::Max), |ui| {
                ui.add_space(0.0);
                ui.label(RichText::new(right).font(reg(11.0)).color(p.text_muted));
            });
        });
    }

    // ======================= Monitor page =======================

    fn render_monitor(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let temps = self.sorted_temps();
        let fan_speeds = self.sorted_fans();
        let subtitle = match &self.snapshot {
            Some(s) => format!(
                "{} 个温度传感器 · {} 个转速传感器 · {} 路可控风扇",
                s.temps.iter().filter(|t| t.value.is_some()).count(),
                s.fans.iter().filter(|f| f.value.is_some()).count(),
                s.controls.len()
            ),
            None => "等待硬件数据…".to_string(),
        };
        let last_update = match &self.snapshot {
            Some(s) => format!("最近更新 {} · 采样 {:.0} ms", s.timestamp, s.update_ms),
            None => "等待数据…".to_string(),
        };
        self.render_header(ui, "监控", &subtitle, &last_update);
        ui.add_space(14.0);

        // Banner
        let elevated = self.is_elevated();
        let banner: Option<String> = if let Some(s) = &self.snapshot {
            if let Some(err) = &s.error {
                Some(format!("硬件访问异常：{}", err))
            } else if !elevated {
                Some(if cfg!(windows) { "未以管理员身份运行：无法加载内核驱动，CPU 温度与主板风扇控制不可用。请以管理员身份重新启动。" } else { "未以 root 权限运行：部分温度与风扇传感器需要 root 权限才能读取，请使用 sudo 重新启动。" }.to_string())
            } else if s.temps.iter().all(|t| t.value.is_none()) && s.controls.is_empty() {
                Some(if cfg!(windows) { "未检测到可用传感器：请确认主板 Super I/O 受支持，或尝试以管理员身份运行。" } else { "未检测到可用传感器：请确认内核已加载 hwmon 驱动（如 nct6775 / coretemp / k10temp），并尝试以 root 权限运行。" }.to_string())
            } else {
                None
            }
        } else {
            None
        };
        if let Some(msg) = banner {
            Frame::new()
                .fill(p.warn_soft)
                .stroke(Stroke::new(1.0, p.warn))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin { left: 12, right: 12, top: 9, bottom: 9 })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(RichText::new(msg).font(reg(12.0)).color(p.warn)).wrap(),
                    );
                });
            ui.add_space(14.0);
        }

        ui.label(RichText::new("温度传感器").font(bold(13.5)).color(p.text));
        ui.add_space(8.0);
        if temps.is_empty() {
            empty_card(ui, &p, "未检测到温度传感器。");
        } else {
            let gap = 10.0;
            let avail = ui.available_width();
            let cols = (((avail + gap) / (212.0 + gap)).floor() as usize).clamp(1, 8);
            let card_w = ((avail - gap * (cols - 1) as f32) / cols as f32).floor().max(160.0);
            for chunk in temps.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                    for t in chunk {
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(card_w, 110.0), Sense::hover());
                        paint_temp_card(ui, rect, t, &p);
                    }
                });
                ui.add_space(gap);
            }
        }

        ui.add_space(16.0);
        ui.label(RichText::new("风扇转速").font(bold(13.5)).color(p.text));
        ui.add_space(8.0);
        if fan_speeds.is_empty() {
            empty_card(ui, &p, "未检测到风扇转速传感器（主板 Super I/O 通道通常需要管理员权限才能读取）。");
        } else {
            let gap = 10.0;
            let avail = ui.available_width();
            let cols = (((avail + gap) / (212.0 + gap)).floor() as usize).clamp(1, 8);
            let card_w = ((avail - gap * (cols - 1) as f32) / cols as f32).floor().max(160.0);
            for chunk in fan_speeds.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                    for f in chunk {
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(card_w, 110.0), Sense::hover());
                        paint_speed_card(ui, rect, f, &p);
                    }
                });
                ui.add_space(gap);
            }
        }
    }

    // ======================= Fans page =======================

    fn render_fans_page(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let last_update = match &self.snapshot {
            Some(s) => format!("最近更新 {} · 采样 {:.0} ms", s.timestamp, s.update_ms),
            None => "等待数据…".to_string(),
        };
        let mut reset_clicked = false;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("风扇控制").font(bold(22.0)).color(p.text));
                ui.add_space(2.0);
                ui.label(
                    RichText::new("为每一路 PWM 通道选择默认、手动或温度曲线控制")
                        .font(reg(12.0))
                        .color(p.text_secondary),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if flat_button(ui, "全部恢复默认", Some(IconKind::Reset), &p).clicked() {
                    reset_clicked = true;
                }
                ui.add_space(12.0);
                ui.label(RichText::new(&last_update).font(reg(11.0)).color(p.text_muted));
            });
        });
        ui.add_space(14.0);

        let mut fans = std::mem::take(&mut self.cfg.Fans);
        let mut curve_states = std::mem::take(&mut self.curve_states);
        let mut manual_edits = std::mem::take(&mut self.manual_edits);
        let options = self.build_temp_options(&fans);
        let snapshot = self.snapshot.clone();
        let mut fans_changed = false;

        if reset_clicked {
            let mut any = false;
            for f in fans.iter_mut() {
                if f.Mode != FanMode::Default {
                    f.Mode = FanMode::Default;
                    any = true;
                }
            }
            if any {
                fans_changed = true;
            }
        }

        if fans.is_empty() {
            Frame::new()
                .fill(p.surface)
                .stroke(Stroke::new(1.0, p.border_soft))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin { left: 18, right: 18, top: 16, bottom: 16 })
                .show(ui, |ui| {
                    ui.set_width(520.0);
                    ui.label(RichText::new("未检测到可控制的风扇通道").font(bold(13.5)).color(p.text));
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(if cfg!(windows) { "请确认已以管理员身份运行，且主板 Super I/O（如 Nuvoton NCT6793D / NCT6798D）受支持。" } else { "Linux 版当前仅展示 hwmon 传感器读数，暂不支持写入 PWM 调速；如需查看主板风扇转速，请确认已加载 nct6775 / it87 等内核驱动并以 root 运行。" })
                                .font(reg(12.0))
                                .color(p.text_secondary),
                        )
                        .wrap(),
                    );
                });
        } else {
            let gap = 12.0;
            let avail = ui.available_width();
            let cols = (((avail + gap) / (420.0 + gap)).floor() as usize).clamp(1, 4);
            let outer_w = ((avail - gap * (cols - 1) as f32) / cols as f32).floor().max(384.0);
            let inner_w = outer_w - 34.0;
            let count = fans.len();
            for start in (0..count).step_by(cols) {
                let end = (start + cols).min(count);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                    for fan in &mut fans[start..end] {
                        let ctrl = snapshot
                            .as_ref()
                            .and_then(|s| s.controls.iter().find(|c| c.id == fan.Id));
                        let (live_temp, live_label) = resolve_temp_from(snapshot.as_ref(), &fan.TempSource);
                        let state = curve_states.entry(fan.Id.clone()).or_default();
                        render_fan_card(
                            ui,
                            inner_w,
                            fan,
                            ctrl,
                            &options,
                            live_temp,
                            &live_label,
                            state,
                            &mut manual_edits,
                            &p,
                            &mut fans_changed,
                        );
                    }
                });
                ui.add_space(gap);
            }
        }

        self.cfg.Fans = fans;
        self.curve_states = curve_states;
        self.manual_edits = manual_edits;

        ui.add_space(4.0);
        ui.label(
            RichText::new("提示：程序退出时会自动将所有受控风扇交还 BIOS 默认策略。")
                .font(reg(11.0))
                .color(p.text_muted),
        );

        if fans_changed {
            self.on_fan_changed();
        }
    }

    // ======================= Hardware page =======================

    fn render_hardware(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let (subtitle, last_update) = match &self.snapshot {
            Some(s) => (
                format!("共 {} 个硬件设备", s.devices.len()),
                format!("最近更新 {} · 采样 {:.0} ms", s.timestamp, s.update_ms),
            ),
            None => ("等待硬件数据…".to_string(), "等待数据…".to_string()),
        };
        self.render_header(ui, "硬件信息", &subtitle, &last_update);
        ui.add_space(14.0);

        let devices: Vec<DeviceInfo> = self
            .snapshot
            .as_ref()
            .map(|s| s.devices.clone())
            .unwrap_or_default();
        let cpuz = self.cpuz.clone();
        let gpuz = self.gpuz.clone();
        let disks = self.disks.clone();

        let dash = |s: &str| -> String {
            let t = s.trim();
            if t.is_empty() || t == "—" {
                "—".to_string()
            } else {
                t.to_string()
            }
        };

        // ---- 硬件概览：核心规格 + 实时运行状态 ----
        let cpu_name = cpuz
            .as_ref()
            .map(|c| c.cpu.name.trim().to_string())
            .filter(|s| !s.is_empty() && s != "—")
            .unwrap_or_else(|| "未知处理器".to_string());
        let cores_threads = match cpuz.as_ref() {
            Some(c) if c.cpu.cores > 0 && c.cpu.threads > 0 => {
                format!("{} 核 / {} 线程", c.cpu.cores, c.cpu.threads)
            }
            _ => self.sysinfo.logical_processors.clone(),
        };
        let board = cpuz
            .as_ref()
            .map(|c| {
                let m = &c.mainboard;
                let parts: Vec<&str> = [m.manufacturer.trim(), m.product.trim()]
                    .into_iter()
                    .filter(|s| !s.is_empty() && *s != "—")
                    .collect();
                if parts.is_empty() {
                    "—".to_string()
                } else {
                    parts.join(" ")
                }
            })
            .unwrap_or_else(|| "—".to_string());
        let chipset = cpuz
            .as_ref()
            .map(|c| dash(&c.mainboard.chipset))
            .unwrap_or_else(|| "—".to_string());
        let bios_version = cpuz
            .as_ref()
            .map(|c| {
                let m = &c.mainboard;
                let brand = dash(&m.bios_brand);
                let ver = dash(&m.bios_version);
                match (brand.as_str(), ver.as_str()) {
                    ("—", "—") => "—".to_string(),
                    ("—", v) => v.to_string(),
                    (b, "—") => b.to_string(),
                    (b, v) => format!("{} {}", b, v),
                }
            })
            .unwrap_or_else(|| "—".to_string());
        let bios_date = cpuz
            .as_ref()
            .map(|c| dash(&c.mainboard.bios_date))
            .unwrap_or_else(|| "—".to_string());
        let mem_text = match cpuz.as_ref() {
            Some(c) => {
                let m = &c.memory;
                let cap = if self.sysinfo.total_memory.trim().is_empty()
                    || self.sysinfo.total_memory == "未知"
                {
                    dash(&m.total)
                } else {
                    self.sysinfo.total_memory.trim().to_string()
                };
                let mut parts: Vec<String> = Vec::new();
                if !cap.is_empty() && cap != "—" && cap != "未知" {
                    parts.push(cap);
                }
                let kind = dash(&m.kind);
                if kind != "—" {
                    parts.push(kind);
                }
                let channels = dash(&m.channels);
                if channels != "—" {
                    parts.push(channels);
                }
                if parts.is_empty() {
                    "—".to_string()
                } else {
                    parts.join(" · ")
                }
            }
            None => dash(&self.sysinfo.total_memory),
        };
        let mem_freq = cpuz
            .as_ref()
            .map(|c| dash(&c.memory.dram_freq))
            .unwrap_or_else(|| "—".to_string());
        let mem_slots = cpuz
            .as_ref()
            .map(|c| dash(&c.memory.slots))
            .unwrap_or_else(|| "—".to_string());
        let mem_usage = self
            .snapshot
            .as_ref()
            .and_then(|s| s.devices.iter().find(|d| d.group == "内存"))
            .and_then(|d| {
                d.key_readings
                    .iter()
                    .find(|(k, _)| k == "Memory")
                    .map(|(_, v)| v.clone())
            })
            .unwrap_or_else(|| "—".to_string());
        let gpu_name = gpuz
            .as_ref()
            .map(|g| g.info.name.trim().to_string())
            .filter(|s| !s.is_empty() && s != "—" && s != "未检测到显卡")
            .or_else(|| {
                cpuz.as_ref()
                    .map(|c| c.graphics.name.trim().to_string())
                    .filter(|s| !s.is_empty() && s != "—" && s != "未检测到显卡")
            })
            .unwrap_or_else(|| "未检测到显卡".to_string());
        let vram = gpuz
            .as_ref()
            .map(|g| dash(&g.info.memory_size))
            .filter(|s| s != "—")
            .or_else(|| cpuz.as_ref().map(|c| dash(&c.graphics.vram)).filter(|s| s != "—"))
            .unwrap_or_else(|| "—".to_string());
        let gpu_driver = cpuz
            .as_ref()
            .map(|c| dash(&c.graphics.driver_version))
            .filter(|s| s != "—")
            .or_else(|| gpuz.as_ref().map(|g| dash(&g.info.driver_version)).filter(|s| s != "—"))
            .unwrap_or_else(|| "—".to_string());

        let live = self.snapshot.as_ref().and_then(|s| s.live_cpu.as_ref());
        let cpu_freq = live
            .and_then(|l| l.core_speed_mhz)
            .map(fmt_freq_mhz)
            .unwrap_or_else(|| "—".to_string());
        let cpu_volt = live
            .and_then(|l| l.voltage)
            .map(|v| format!("{:.3} V", v))
            .unwrap_or_else(|| "—".to_string());
        let cpu_temp = self
            .snapshot
            .as_ref()
            .and_then(|s| max_temp_in_group(s, "CPU"))
            .map(fmt_temp)
            .unwrap_or_else(|| "—".to_string());
        let gpu_temp = self
            .snapshot
            .as_ref()
            .and_then(|s| max_temp_in_group(s, "GPU"))
            .map(fmt_temp)
            .unwrap_or_else(|| "—".to_string());
        let disk_temp = disks
            .as_ref()
            .and_then(|list| {
                list.iter()
                    .filter_map(|d| d.temperature)
                    .filter(|t| *t > 0.0 && *t < 100.0)
                    .fold(None, |acc: Option<f32>, t| {
                        Some(acc.map(|a| a.max(t)).unwrap_or(t))
                    })
            })
            .or_else(|| self.snapshot.as_ref().and_then(|s| max_temp_in_group(s, "存储")))
            .map(fmt_temp)
            .unwrap_or_else(|| "—".to_string());
        let max_fan = self
            .snapshot
            .as_ref()
            .and_then(max_fan_rpm)
            .map(|v| format!("{:.0} RPM", v))
            .unwrap_or_else(|| "—".to_string());

        let mut overview_rows: Vec<(&str, String)> = vec![
            ("处理器", cpu_name),
            ("核心 / 线程", cores_threads),
            ("当前频率", cpu_freq),
            ("核心电压", cpu_volt),
            ("主板", board),
            ("芯片组", chipset),
            ("BIOS 版本", bios_version),
            ("BIOS 日期", bios_date),
            ("内存", mem_text),
            ("内存频率", mem_freq),
            ("内存插槽", mem_slots),
            ("内存使用率", mem_usage),
            ("显卡", gpu_name),
            ("显存容量", vram),
            ("显卡驱动", gpu_driver),
            ("CPU 温度", cpu_temp),
            ("显卡温度", gpu_temp),
            ("硬盘温度", disk_temp),
            ("最高风扇转速", max_fan),
        ];
        if let Some(c) = cpuz.as_ref() {
            if !c.graphics.others.is_empty() {
                if let Some(pos) = overview_rows.iter().position(|(k, _)| *k == "显卡") {
                    overview_rows.insert(pos + 1, ("其他显卡", c.graphics.others.join("、")));
                }
            }
        }
        settings_card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("硬件概览").font(bold(13.5)).color(p.text));
                ui.add_space(6.0);
                ui.label(RichText::new("核心规格与实时运行状态").font(reg(11.5)).color(p.text_muted));
            });
            ui.add_space(8.0);
            if ui.available_width() >= 900.0 {
                info_grid(ui, &p, &overview_rows, 2, 112.0);
            } else {
                info_rows(ui, &p, &overview_rows);
            }
        });
        ui.add_space(12.0);

        // ---- 存储设备 ----
        settings_card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("存储设备").font(bold(13.5)).color(p.text));
                ui.add_space(6.0);
                let note = match &disks {
                    Some(list) if !list.is_empty() => {
                        format!("共 {} 块硬盘 · 型号 / 容量 / 健康状态 / 温度", list.len())
                    }
                    _ => "硬盘型号、容量、健康状态与温度".to_string(),
                };
                ui.label(RichText::new(note).font(reg(11.5)).color(p.text_muted));
            });
            ui.add_space(8.0);
            match &disks {
                Some(list) if !list.is_empty() => {
                    let labels: Vec<String> =
                        (0..list.len()).map(|i| format!("磁盘 {}", i)).collect();
                    let values: Vec<String> = list.iter().map(fmt_disk_summary).collect();
                    let rows: Vec<(&str, String)> = labels
                        .iter()
                        .zip(values.into_iter())
                        .map(|(l, v)| (l.as_str(), v))
                        .collect();
                    info_rows(ui, &p, &rows);
                }
                Some(_) => {
                    ui.label(
                        RichText::new("未检测到硬盘设备。")
                            .font(reg(12.0))
                            .color(p.text_secondary),
                    );
                }
                None => {
                    ui.label(
                        RichText::new("正在读取硬盘信息…")
                            .font(reg(12.0))
                            .color(p.text_secondary),
                    );
                }
            }
        });
        ui.add_space(12.0);

        // ---- 系统信息 + 硬件设备 ----
        let rows: Vec<(&str, String)> = vec![
            ("计算机名", self.sysinfo.computer_name.clone()),
            ("操作系统", self.sysinfo.os.clone()),
            ("系统架构", self.sysinfo.architecture.clone()),
            ("逻辑处理器", self.sysinfo.logical_processors.clone()),
            ("物理内存", self.sysinfo.total_memory.clone()),
            ("系统运行时间", fmt_uptime(win::uptime_secs())),
            ("程序运行时", self.sysinfo.runtime.clone()),
        ];

        settings_card(ui, &p, |ui| {
            let w = ui.available_width();
            ui.label(RichText::new("系统信息").font(bold(13.5)).color(p.text));
            ui.add_space(8.0);
            if w >= 900.0 {
                info_grid(ui, &p, &rows, 2, 112.0);
            } else {
                info_rows(ui, &p, &rows);
            }

            ui.add_space(14.0);
            let (line_rect, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
            ui.painter().rect_filled(line_rect, 0, p.border_soft);
            ui.add_space(14.0);

            ui.horizontal(|ui| {
                ui.label(RichText::new("硬件设备").font(bold(13.5)).color(p.text));
                ui.add_space(6.0);
                ui.label(
                    RichText::new("由内置纯 Rust 硬件引擎识别 · 显示关键传感器读数")
                        .font(reg(11.5))
                        .color(p.text_muted),
                );
            });
            ui.add_space(10.0);

            if devices.is_empty() {
                ui.label(
                    RichText::new("尚未枚举到硬件设备。")
                        .font(reg(12.0))
                        .color(p.text_secondary),
                );
            } else {
                let cols = if w >= 900.0 { 2 } else { 1 };
                let gap = 28.0;
                let cell_w = ((w - gap * (cols - 1) as f32) / cols as f32)
                    .floor()
                    .max(240.0);
                for (row_idx, chunk) in devices.chunks(cols).enumerate() {
                    if row_idx > 0 {
                        ui.add_space(12.0);
                        let (line_rect, _) =
                            ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
                        ui.painter().rect_filled(line_rect, 0, p.border_soft);
                        ui.add_space(12.0);
                    }
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
                        for d in chunk {
                            ui.allocate_ui_with_layout(
                                Vec2::new(cell_w, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_width(cell_w);
                                    render_device_section(ui, d, &p, cell_w);
                                },
                            );
                        }
                    });
                }
            }
        });
    }

    // ======================= CPU-Z style hardware parameters page =======================

    fn render_cpuz(&mut self, ui: &mut Ui) {
        let p = self.palette;
        self.render_header(
            ui,
            "硬件参数",
            "CPU-Z 风格 · 处理器 / 主板 / 内存 / SPD / 显卡 详细信息",
            "只读信息",
        );
        ui.add_space(14.0);

        let tabs = ["CPU", "主板", "内存", "SPD", "显卡"];
        if let Some(i) = segmented(ui, "cpuz_tabs", &tabs, self.cpuz_tab, &p) {
            self.cpuz_tab = i;
        }
        ui.add_space(12.0);

        let Some(data) = self.cpuz.clone() else {
            settings_card(ui, &p, |ui| {
                ui.label(RichText::new("正在读取硬件参数…").font(reg(12.0)).color(p.text_secondary));
            });
            return;
        };

        match self.cpuz_tab {
            0 => {
                let live = self.snapshot.as_ref().and_then(|s| s.live_cpu.as_ref());
                let speed = live
                    .and_then(|l| l.core_speed_mhz)
                    .map(|v| format!("{:.2} MHz", v))
                    .unwrap_or_else(|| "—".to_string());
                let mult = live
                    .and_then(|l| l.multiplier)
                    .map(|v| format!("{:.2} x", v))
                    .unwrap_or_else(|| "—".to_string());
                let bus = live
                    .and_then(|l| l.bus_mhz)
                    .map(|v| format!("{:.2} MHz", v))
                    .unwrap_or_else(|| "—".to_string());
                let volt = live
                    .and_then(|l| l.voltage)
                    .map(|v| format!("{:.3} V", v))
                    .unwrap_or_else(|| "—".to_string());
                let c = &data.cpu;
                let rows = vec![
                    ("名称", c.name.clone()),
                    ("代号", c.codename.clone()),
                    ("最大 TDP", c.tdp.clone()),
                    ("插槽", c.socket.clone()),
                    ("核心电压", volt),
                    ("规格", c.spec.clone()),
                    ("系列", c.family.clone()),
                    ("型号", c.model.clone()),
                    ("步进", c.stepping.clone()),
                    ("扩展系列", c.ext_family.clone()),
                    ("扩展型号", c.ext_model.clone()),
                    ("指令集", c.instructions.clone()),
                    ("核心数", format!("{}", c.cores)),
                    ("线程数", format!("{}", c.threads)),
                    ("当前核心频率", speed),
                    ("倍频", mult),
                    ("总线速度", bus),
                    ("一级数据缓存", c.l1_data.clone()),
                    ("一级指令缓存", c.l1_inst.clone()),
                    ("二级缓存", c.l2.clone()),
                    ("三级缓存", c.l3.clone()),
                ];
                cpuz_card(ui, &p, "处理器 (CPU)", &rows);
            }
            1 => {
                let m = &data.mainboard;
                let rows = vec![
                    ("制造商", m.manufacturer.clone()),
                    ("型号", m.product.clone()),
                    ("芯片组", m.chipset.clone()),
                    ("LPCIO", m.lpcio.clone()),
                    ("BIOS 品牌", m.bios_brand.clone()),
                    ("BIOS 版本", m.bios_version.clone()),
                    ("BIOS 日期", m.bios_date.clone()),
                    ("BIOS 类型", m.bios_type.clone()),
                ];
                cpuz_card(ui, &p, "主板 (Mainboard)", &rows);
            }
            2 => {
                let m = &data.memory;
                let rows = vec![
                    ("类型", m.kind.clone()),
                    ("容量", m.total.clone()),
                    ("通道数", m.channels.clone()),
                    ("内存频率", m.dram_freq.clone()),
                    ("时序", m.timings.clone()),
                    ("插槽使用", m.slots.clone()),
                ];
                cpuz_card(ui, &p, "内存 (Memory)", &rows);
            }
            3 => {
                let populated: Vec<&crate::hw::cpuz::SpdInfo> =
                    data.spd.iter().filter(|s| s.populated).collect();
                if populated.is_empty() {
                    cpuz_card(
                        ui,
                        &p,
                        "SPD",
                        &[("状态", "未检测到内存插槽信息。".to_string())],
                    );
                    return;
                }
                let labels: Vec<String> = populated
                    .iter()
                    .enumerate()
                    .map(|(i, _)| format!("插槽 {}", i + 1))
                    .collect();
                let label_refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
                self.spd_slot = self.spd_slot.min(populated.len() - 1);
                if let Some(i) = segmented(ui, "cpuz_spd_slots", &label_refs, self.spd_slot, &p) {
                    self.spd_slot = i;
                }
                ui.add_space(12.0);
                let s = populated[self.spd_slot];
                let rows = vec![
                    ("插槽", s.slot.clone()),
                    ("模块容量", s.module_size.clone()),
                    ("类型", s.kind.clone()),
                    ("最大带宽", s.max_bandwidth.clone()),
                    ("制造商", s.manufacturer.clone()),
                    ("零件号", s.part_number.clone()),
                    ("序列号", s.serial.clone()),
                    ("生产日期", s.prod_date.clone()),
                    ("秩", s.ranks.clone()),
                    ("时序", s.timings.clone()),
                    ("工作电压", s.voltage.clone()),
                ];
                cpuz_card(ui, &p, "SPD (内存模块)", &rows);
            }
            _ => {
                let g = &data.graphics;
                let mut rows = vec![
                    ("名称", g.name.clone()),
                    ("制造商", g.manufacturer.clone()),
                    ("驱动版本", g.driver_version.clone()),
                    ("驱动日期", g.driver_date.clone()),
                    ("显存容量", g.vram.clone()),
                ];
                if !g.others.is_empty() {
                    rows.push(("其他显卡", g.others.join("、")));
                }
                cpuz_card(ui, &p, "显卡 (Graphics)", &rows);
            }
        }
    }

    // ======================= GPU-Z style page =======================

    fn render_gpu(&mut self, ui: &mut Ui) {
        let p = self.palette;
        self.render_header(
            ui,
            "显卡信息",
            "GPU-Z 风格 · 显卡参数 / 实时传感器（AMD 显卡支持 ADL）",
            "只读信息",
        );
        ui.add_space(14.0);

        let tabs = ["显卡", "传感器"];
        if let Some(i) = segmented(ui, "gpuz_tabs", &tabs, self.gpuz_tab, &p) {
            self.gpuz_tab = i;
        }
        ui.add_space(12.0);

        let Some(data) = self.gpuz.clone() else {
            settings_card(ui, &p, |ui| {
                ui.label(RichText::new("正在读取显卡信息…").font(reg(12.0)).color(p.text_secondary));
            });
            return;
        };

        match self.gpuz_tab {
            0 => {
                let g = &data.info;
                let left_rows = vec![
                    ("名称", g.name.clone()),
                    ("GPU 代号", g.codename.clone()),
                    ("修订版本", g.revision.clone()),
                    ("工艺", g.technology.clone()),
                    ("发布日期", g.release_date.clone()),
                    ("BIOS 版本", g.bios_version.clone()),
                    ("设备 ID", g.device_id.clone()),
                    ("子厂商", g.subvendor.clone()),
                    ("总线接口", g.bus_interface.clone()),
                ];
                let right_rows = vec![
                    ("显存类型", g.memory_type.clone()),
                    ("显存容量", g.memory_size.clone()),
                    ("GPU 时钟", g.gpu_clock.clone()),
                    ("显存时钟", g.memory_clock.clone()),
                    ("驱动版本", g.driver_version.clone()),
                    ("驱动日期", g.driver_date.clone()),
                    ("驱动类型", g.driver_type.clone()),
                    ("驱动提供商", g.driver_provider.clone()),
                ];
                two_col_cards(
                    ui,
                    &p,
                    |ui| {
                        ui.label(RichText::new("显卡 (GPU)").font(bold(13.5)).color(p.text));
                        ui.add_space(6.0);
                        info_rows(ui, &p, &left_rows);
                    },
                    |ui| {
                        ui.label(RichText::new("显存 / 时钟 / 驱动").font(bold(13.5)).color(p.text));
                        ui.add_space(6.0);
                        info_rows(ui, &p, &right_rows);
                    },
                );
                if g.name.contains("Radeon") && !g.memory_size.contains("GB") {
                    ui.add_space(8.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new("提示：核显（APU）与系统内存共享显存，显存容量取自 Windows 驱动报告值。")
                                .font(reg(11.0))
                                .color(p.text_muted),
                        )
                        .wrap(),
                    );
                }
            }
            _ => {
                if data.sensors.is_empty() {
                    settings_card(ui, &p, |ui| {
                        let msg = if data.note.is_empty() {
                            "未检测到可用的显卡传感器。".to_string()
                        } else {
                            data.note.clone()
                        };
                        ui.add(egui::Label::new(RichText::new(msg).font(reg(12.0)).color(p.text_secondary)).wrap());
                    });
                    return;
                }
                settings_card(ui, &p, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("实时传感器").font(bold(13.5)).color(p.text));
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!("共 {} 项", data.sensors.len()))
                                .font(reg(11.5))
                                .color(p.text_muted),
                        );
                    });
                    ui.add_space(8.0);
                    let avail = ui.available_width();
                    let gap = 14.0;
                    let w_name = 170.0;
                    let w_val = 100.0;
                    let w_min = 88.0;
                    let w_max = 88.0;
                    let spark_w = (avail - w_name - w_val - w_min - w_max - gap * 4.0).max(120.0);
                    let row_h = 24.0;
                    let header = |ui: &mut Ui, text: &str, w: f32| {
                        fixed_cell(ui, w, 22.0, |ui| {
                            ui.label(RichText::new(text).font(bold(11.5)).color(p.text_secondary));
                        });
                    };
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
                        header(ui, "传感器", w_name);
                        header(ui, "当前值", w_val);
                        header(ui, "最小值", w_min);
                        header(ui, "最大值", w_max);
                        header(ui, "历史曲线", spark_w);
                    });
                    ui.add_space(4.0);
                    for s in &data.sensors {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
                            fixed_cell(ui, w_name, row_h, |ui| {
                                let name = elide(ui, &s.label, reg(12.0), w_name);
                                ui.label(RichText::new(name).font(reg(12.0)).color(p.text));
                            });
                            fixed_cell(ui, w_val, row_h, |ui| {
                                ui.label(RichText::new(&s.value).font(bold(12.0)).color(p.accent));
                            });
                            fixed_cell(ui, w_min, row_h, |ui| {
                                ui.label(RichText::new(&s.min).font(reg(11.5)).color(p.text_secondary));
                            });
                            fixed_cell(ui, w_max, row_h, |ui| {
                                ui.label(RichText::new(&s.max).font(reg(11.5)).color(p.text_secondary));
                            });
                            sparkline(ui, &s.history, &p, spark_w, 20.0);
                        });
                        ui.add_space(4.0);
                    }
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(RichText::new(&data.note).font(reg(11.0)).color(p.text_muted)).wrap(),
                    );
                });
            }
        }
    }

    // ======================= Disk S.M.A.R.T. page =======================

    fn render_disk(&mut self, ui: &mut Ui) {
        let p = self.palette;
        self.render_header(
            ui,
            "硬盘信息",
            "S.M.A.R.T. 健康状态 · 磁盘详细信息",
            "只读信息",
        );
        ui.add_space(14.0);

        let Some(disks) = self.disks.clone() else {
            settings_card(ui, &p, |ui| {
                ui.label(RichText::new("正在读取硬盘信息…").font(reg(12.0)).color(p.text_secondary));
            });
            return;
        };
        if disks.is_empty() {
            settings_card(ui, &p, |ui| {
                ui.label(RichText::new("未检测到硬盘设备。").font(reg(12.0)).color(p.text_secondary));
            });
            return;
        }

        if disks.len() > 1 {
            let labels: Vec<String> = disks
                .iter()
                .enumerate()
                .map(|(i, _)| format!("磁盘 {}", i))
                .collect();
            let label_refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
            self.disk_sel = self.disk_sel.min(disks.len() - 1);
            if let Some(i) = segmented(ui, "disk_sel", &label_refs, self.disk_sel, &p) {
                self.disk_sel = i;
            }
            ui.add_space(12.0);
        }
        self.disk_sel = self.disk_sel.min(disks.len() - 1);
        let d = &disks[self.disk_sel];

        let health_color = match d.health {
            Health::Good => p.success,
            Health::Warn => p.warn,
            Health::Bad => p.danger,
            Health::Unknown => p.text_muted,
        };
        let or_dash = |s: &str| {
            if s.trim().is_empty() {
                "—".to_string()
            } else {
                s.to_string()
            }
        };
        let size_text = if d.size_bytes > 0 {
            format!(
                "{}（{} 字节）",
                crate::hw::smart::fmt_bytes(d.size_bytes),
                d.size_bytes
            )
        } else {
            "—".to_string()
        };

        let mut summary_rows: Vec<(&str, String)> = vec![
            ("型号", or_dash(&d.model)),
            ("固件", or_dash(&d.firmware)),
            ("序列号", or_dash(&d.serial)),
            ("接口", or_dash(&d.bus)),
            ("磁盘类型", or_dash(&d.media)),
            ("容量", size_text),
            ("盘符", if d.letters.is_empty() { "—".to_string() } else { d.letters.clone() }),
            ("健康状态", d.health.label().to_string()),
        ];
        if let Some(t) = d.temperature {
            summary_rows.push(("温度", format!("{:.1} °C", t)));
        }
        if let Some(l) = d.life_percent {
            summary_rows.push(("剩余寿命", format!("{:.0} %", l)));
        }
        let detail_rows: Vec<(&str, String)> = d
            .details
            .iter()
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect();

        two_col_cards(
            ui,
            &p,
            |ui| {
                ui.horizontal(|ui| {
                    let title = format!("磁盘 {} · {}", d.index, d.model);
                    let tw = (ui.available_width() - 96.0).max(120.0);
                    let title = elide(ui, &title, bold(13.5), tw);
                    ui.label(RichText::new(title).font(bold(13.5)).color(p.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("● {}", d.health.label()))
                                .font(bold(12.5))
                                .color(health_color),
                        );
                    });
                });
                ui.add_space(8.0);
                info_rows(ui, &p, &summary_rows);
            },
            |ui| {
                ui.label(RichText::new("S.M.A.R.T. 详细信息").font(bold(13.5)).color(p.text));
                ui.add_space(6.0);
                if detail_rows.is_empty() {
                    ui.label(
                        RichText::new("未读取到 S.M.A.R.T. 健康数据。")
                            .font(reg(12.0))
                            .color(p.text_secondary),
                    );
                } else {
                    info_rows(ui, &p, &detail_rows);
                }
                if let Some(note) = &d.note {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(RichText::new(note).font(reg(11.5)).color(p.text_muted)).wrap(),
                    );
                }
            },
        );

        if !d.smart.is_empty() {
            ui.add_space(12.0);
            settings_card(ui, &p, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("S.M.A.R.T. 属性").font(bold(13.5)).color(p.text));
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("共 {} 项", d.smart.len()))
                            .font(reg(11.5))
                            .color(p.text_muted),
                    );
                });
                ui.add_space(8.0);
                let avail = ui.available_width();
                let gap = 16.0;
                let w_id = 44.0;
                let w_name = (avail * 0.26).clamp(150.0, 300.0);
                let w_val = 64.0;
                let w_worst = 64.0;
                let w_thr = 64.0;
                let w_raw = (avail - w_id - w_name - w_val - w_worst - w_thr - gap * 5.0).max(120.0);
                let row_h = 25.0;
                let header = |ui: &mut Ui, text: &str, w: f32| {
                    fixed_cell(ui, w, 22.0, |ui| {
                        ui.label(RichText::new(text).font(bold(11.5)).color(p.text_secondary));
                    });
                };
                let cell = |ui: &mut Ui, text: &str, w: f32, font: FontId, color: Color32| {
                    fixed_cell(ui, w, row_h, |ui| {
                        let text = elide(ui, text, font.clone(), w);
                        ui.label(RichText::new(text).font(font).color(color));
                    });
                };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
                    header(ui, "ID", w_id);
                    header(ui, "属性名称", w_name);
                    header(ui, "当前", w_val);
                    header(ui, "最差", w_worst);
                    header(ui, "阈值", w_thr);
                    header(ui, "原始值", w_raw);
                });
                ui.add_space(3.0);
                for a in &d.smart {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
                        cell(ui, &format!("{:02}", a.id), w_id, reg(11.5), p.text_muted);
                        cell(ui, &a.name, w_name, reg(12.0), p.text);
                        cell(ui, &a.value.to_string(), w_val, reg(11.5), p.text_secondary);
                        cell(ui, &a.worst.to_string(), w_worst, reg(11.5), p.text_secondary);
                        let thr = if a.threshold > 0 { a.threshold.to_string() } else { "—".to_string() };
                        cell(ui, &thr, w_thr, reg(11.5), p.text_secondary);
                        cell(ui, &a.raw, w_raw, reg(11.5), p.text);
                    });
                    ui.add_space(3.0);
                }
            });
        }
    }

    // ======================= Store page =======================

    fn poll_store_tasks(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.store_rx.take() else {
            return;
        };
        let mut keep_rx = true;
        let mut finished: Option<(bool, String)> = None;
        loop {
            match rx.try_recv() {
                Ok(StoreEvent::Stage { id, text, progress }) => {
                    self.store_installing = Some(id);
                    self.store_task_text = Some(text);
                    self.store_task_progress = progress;
                }
                Ok(StoreEvent::Done { ok, message, .. }) => {
                    finished = Some((ok, message));
                    keep_rx = false;
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    keep_rx = false;
                    break;
                }
            }
        }
        if keep_rx {
            self.store_rx = Some(rx);
        }
        if let Some((ok, message)) = finished {
            self.store_installing = None;
            self.store_task_text = None;
            self.store_task_progress = None;
            self.store_notice = Some((message.clone(), ok));
            if !ok && self.store_update_total > 0 {
                self.store_update_failed.push(message);
            }
            let batch_active = self.store_update_total > 0;
            if ok {
                self.store_installed = None;
                self.sw_list = None;
                if !batch_active {
                    self.store_updates.clear();
                    // 递增代次，使仍在进行中的旧检查结果被丢弃，避免回填过期版本信息。
                    self.store_update_gen = self.store_update_gen.wrapping_add(1);
                    self.store_updates_checked = false;
                }
                self.start_installed_scan();
            }
            // 批量更新：接着处理队列里的下一款软件。
            if let Some(next) = self.store_update_queue.pop() {
                let _ = self.start_store_upgrade(&next);
            } else if batch_active {
                let total = self.store_update_total;
                let failed = self.store_update_failed.len();
                let succeeded = total.saturating_sub(failed);
                let summary = if failed == 0 {
                    (format!("全部更新完成：{} 款软件已升级到最新版本", succeeded), true)
                } else {
                    (
                        format!(
                            "批量更新结束：成功 {} 款，失败 {} 款（{}）",
                            succeeded,
                            failed,
                            self.store_update_failed.join("；")
                        ),
                        false,
                    )
                };
                self.store_update_total = 0;
                self.store_update_failed.clear();
                self.store_update_queue.clear();
                self.store_updates.clear();
                self.store_update_gen = self.store_update_gen.wrapping_add(1);
                self.store_updates_checked = false;
                self.start_installed_scan();
                self.store_notice = Some(summary);
            }
            ctx.request_repaint();
        } else if self.store_rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
    }

    /// 通过 winget / 包管理器启动单款软件的更新（调用方需保证当前没有进行中的任务）。
    fn start_store_upgrade(&mut self, id: &str) -> bool {
        if self.store_rx.is_some() {
            return false;
        }
        if let Some(app) = self.store_apps.iter().find(|a| a.id == id).cloned() {
            let (tx, rx) = std::sync::mpsc::channel();
            self.store_rx = Some(rx);
            self.store_installing = Some(app.id.clone());
            self.store_task_text = Some(format!("正在准备更新 {}…", app.name));
            self.store_task_progress = None;
            self.store_notice = None;
            store::upgrade(app, tx);
            true
        } else {
            false
        }
    }

    fn start_store_update_check(&mut self) {
        if self.store_update_rx.is_some() {
            return;
        }
        let ids: Vec<String> = self
            .store_apps
            .iter()
            .map(|a| a.winget.trim().to_string())
            .filter(|w| !w.is_empty())
            .collect();
        let (tx, rx) = std::sync::mpsc::channel();
        self.store_update_rx = Some(rx);
        self.store_update_gen = self.store_update_gen.wrapping_add(1);
        let gen = self.store_update_gen;
        self.store_updates_checked = false;
        std::thread::spawn(move || {
            let res = store::check_upgrades(ids);
            let _ = tx.send((gen, res));
        });
    }

    fn poll_store_update_check(&mut self, ctx: &egui::Context) {
        let result = match &self.store_update_rx {
            Some(rx) => rx.try_recv(),
            None => return,
        };
        match result {
            Ok((gen, res)) => {
                self.store_update_rx = None;
                if gen != self.store_update_gen {
                    // 旧检查已失效，保持 checked=false，下一帧会触发新的检查。
                    ctx.request_repaint();
                    return;
                }
                self.store_updates_checked = true;
                self.store_update_supported = res.winget_available;
                if res.winget_available {
                    if let Some(err) = res.error {
                        self.store_notice =
                            Some((format!("检查软件更新失败：{}", err), false));
                    } else {
                        self.store_updates = res.upgrades;
                        let n = self.count_store_updates();
                        if n > 0 {
                            self.store_notice = Some((
                                format!("发现 {} 款已安装软件有新版本，已在下方「待更新软件」中列出，可逐个更新或点击「全部更新」", n),
                                true,
                            ));
                        }
                    }
                } else {
                    self.store_updates.clear();
                }
                ctx.request_repaint();
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.store_update_rx = None;
                self.store_updates_checked = true;
            }
        }
    }

    fn count_store_updates(&self) -> usize {
        let installed = self.store_installed.as_deref().unwrap_or(&[]);
        self.store_apps
            .iter()
            .filter(|a| {
                let key = a.winget.trim().to_lowercase();
                self.store_updates.contains_key(&key) && store::find_installed(a, installed).is_some()
            })
            .count()
    }

    fn render_store_page(&mut self, ui: &mut Ui) {
        let p = self.palette;
        if self.store_installed.is_none() && self.list_scan_rx.is_none() {
            self.start_installed_scan();
        }
        if self.store_installed.is_some()
            && !self.store_updates_checked
            && self.store_update_rx.is_none()
            && self.store_update_total == 0
        {
            self.start_store_update_check();
        }
        let checking_updates = self.store_update_rx.is_some();
        let installed_list = self.store_installed.clone().unwrap_or_default();
        let mut matched: HashMap<String, String> = HashMap::new();
        for app in &self.store_apps {
            if let Some(ia) = store::find_installed(app, &installed_list) {
                matched.insert(app.id.clone(), ia.id.clone());
            }
        }
        let mut app_updates: HashMap<String, store::UpgradeInfo> = HashMap::new();
        for app in &self.store_apps {
            if matched.contains_key(&app.id) {
                let key = app.winget.trim().to_lowercase();
                if let Some(info) = self.store_updates.get(&key) {
                    app_updates.insert(app.id.clone(), info.clone());
                }
            }
        }
        let cats = store::categories();
        if self.store_cat >= cats.len() {
            self.store_cat = 0;
        }
        let count_text = if self.store_installed.is_none() {
            "正在识别已安装软件…".to_string()
        } else if checking_updates {
            format!(
                "已安装 {} / 共 {} 款 · 正在检查更新…",
                matched.len(),
                self.store_apps.len()
            )
        } else if !app_updates.is_empty() {
            format!(
                "已安装 {} / 共 {} 款 · {} 项可更新",
                matched.len(),
                self.store_apps.len(),
                app_updates.len()
            )
        } else {
            format!("已安装 {} / 共 {} 款", matched.len(), self.store_apps.len())
        };
        self.render_header(
            ui,
            "软件商店",
            &store::catalog_subtitle(),
            &count_text,
        );
        ui.add_space(14.0);

        let busy = self.store_rx.is_some();
        let mut refresh = false;
        let mut check_updates = false;
        let mut update_id: Option<String> = None;
        let mut update_all = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
            Frame::new()
                .fill(p.surface_alt)
                .stroke(Stroke::new(1.0, p.border_soft))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin {
                    left: 10,
                    right: 10,
                    top: 5,
                    bottom: 5,
                })
                .show(ui, |ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.store_search)
                            .frame(false)
                            .font(reg(12.5))
                            .text_color(p.text)
                            .hint_text(
                                RichText::new("搜索软件名称、分类或简介…")
                                    .font(reg(12.0))
                                    .color(p.text_muted),
                            )
                            .desired_width(240.0),
                    );
                });
            if flat_button(ui, "刷新状态", None, &p).clicked() {
                refresh = true;
            }
            if checking_updates {
                ui.add(egui::Spinner::new().size(12.0).color(p.accent));
                ui.label(
                    RichText::new("正在检查更新…")
                        .font(reg(12.0))
                        .color(p.text_muted),
                );
            } else if !self.store_update_supported {
                ui.label(
                    RichText::new("未检测到 winget，无法检查更新")
                        .font(reg(12.0))
                        .color(p.text_muted),
                );
            } else if flat_button(ui, "检查更新", None, &p).clicked() {
                check_updates = true;
            }
            if self.list_scan_rx.is_some() {
                ui.add(egui::Spinner::new().size(12.0).color(p.accent));
            }
        });
        ui.add_space(10.0);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            for (i, label) in cats.iter().enumerate() {
                if store_chip(ui, "store_cat_chip", label, self.store_cat == i, &p) {
                    self.store_cat = i;
                }
            }
        });
        ui.add_space(12.0);

        if let Some(text) = self.store_task_text.clone() {
            Frame::new()
                .fill(p.accent_soft)
                .stroke(Stroke::new(1.0, p.accent))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin {
                    left: 12,
                    right: 12,
                    top: 9,
                    bottom: 9,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                        ui.add(
                            egui::Label::new(RichText::new(text).font(reg(12.0)).color(p.text))
                                .wrap(),
                        );
                    });
                    if let Some(prog) = self.store_task_progress {
                        ui.add_space(6.0);
                        let (bar, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 6.0),
                            Sense::hover(),
                        );
                        let painter = ui.painter();
                        painter.rect_filled(bar, CornerRadius::same(3), p.track);
                        let w = bar.width() * prog.clamp(0.0, 1.0);
                        if w > 1.0 {
                            painter.rect_filled(
                                Rect::from_min_size(bar.min, Vec2::new(w, bar.height())),
                                CornerRadius::same(3),
                                p.accent,
                            );
                        }
                    }
                });
            ui.add_space(10.0);
        }
        if let Some((msg, ok)) = self.store_notice.clone() {
            let (fill, stroke, fg) = if ok {
                (p.surface_alt, p.success, p.text)
            } else {
                (p.warn_soft, p.danger, p.danger)
            };
            Frame::new()
                .fill(fill)
                .stroke(Stroke::new(1.0, stroke))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin {
                    left: 12,
                    right: 12,
                    top: 9,
                    bottom: 9,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(RichText::new(msg).font(reg(12.0)).color(fg)).wrap(),
                    );
                });
            ui.add_space(10.0);
        }

        // 待更新软件列表：把所有已安装且有新版本的软件汇总到一处，支持逐个或全部更新。
        if !app_updates.is_empty() {
            let update_list: Vec<(store::StoreApp, store::UpgradeInfo)> = self
                .store_apps
                .iter()
                .filter_map(|a| app_updates.get(&a.id).map(|u| (a.clone(), u.clone())))
                .collect();
            let n = update_list.len();
            let installing_id = self.store_installing.clone();
            let batch_left = if self.store_update_total > 0 {
                self.store_update_queue.len() + 1
            } else {
                0
            };
            settings_card(ui, &p, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("待更新软件").font(bold(13.5)).color(p.text));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("共 {} 项", n))
                            .font(reg(11.5))
                            .color(p.text_muted),
                    );
                    if batch_left > 0 {
                        ui.add_space(6.0);
                        ui.add(egui::Spinner::new().size(12.0).color(p.accent));
                        ui.label(
                            RichText::new(format!("批量更新中，剩余 {} 项", batch_left))
                                .font(reg(11.5))
                                .color(p.accent),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if solid_button_enabled(ui, "全部更新", p.accent, &p, !busy).clicked() {
                            update_all = true;
                        }
                    });
                });
                ui.add_space(8.0);
                for (i, (app, up)) in update_list.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(6.0);
                    }
                    let is_busy = installing_id.as_deref() == Some(app.id.as_str());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
                        let (irect, _) =
                            ui.allocate_exact_size(Vec2::new(28.0, 28.0), Sense::hover());
                        let col = parse_hex_color(&app.color).unwrap_or(p.accent);
                        let painter = ui.painter();
                        painter.rect_filled(irect, CornerRadius::same(6), col);
                        let initial = app
                            .name
                            .chars()
                            .next()
                            .map(|c| c.to_uppercase().to_string())
                            .unwrap_or_default();
                        painter.text(
                            irect.center(),
                            Align2::CENTER_CENTER,
                            initial,
                            bold(13.0),
                            Color32::WHITE,
                        );
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
                            ui.label(
                                RichText::new(&app.name).font(bold(12.5)).color(p.text),
                            );
                            ui.label(
                                RichText::new(format!("{} · {}", app.publisher, app.category))
                                    .font(reg(10.5))
                                    .color(p.text_muted),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if is_busy {
                                ui.add(egui::Spinner::new().size(12.0).color(p.accent));
                                ui.label(
                                    RichText::new("更新中…").font(reg(11.5)).color(p.accent),
                                );
                            } else if solid_button_enabled(ui, "更新", p.accent, &p, !busy)
                                .clicked()
                            {
                                update_id = Some(app.id.clone());
                            }
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(format!("{} → {}", up.current, up.available))
                                    .font(reg(11.5))
                                    .color(p.accent),
                            );
                        });
                    });
                }
            });
            ui.add_space(10.0);
        }

        let query = self.store_search.trim().to_lowercase();
        let cat_name = cats[self.store_cat];
        let filtered: Vec<store::StoreApp> = self
            .store_apps
            .iter()
            .filter(|a| {
                (cat_name == "全部" || a.category == cat_name)
                    && (query.is_empty()
                        || a.name.to_lowercase().contains(&query)
                        || a.publisher.to_lowercase().contains(&query)
                        || a.desc.to_lowercase().contains(&query)
                        || a.category.to_lowercase().contains(&query))
            })
            .cloned()
            .collect();
        let mut install_id: Option<String> = None;
        let mut homepage_url: Option<String> = None;
        let mut manage_id: Option<String> = None;

        if filtered.is_empty() {
            empty_card(ui, &p, "没有匹配的软件。");
        } else {
            let gap = 12.0;
            let avail = ui.available_width();
            let cols = (((avail + gap) / (360.0 + gap)).floor() as usize).clamp(1, 4);
            let card_w = ((avail - gap * (cols - 1) as f32) / cols as f32)
                .floor()
                .max(260.0);
            let installing_id = self.store_installing.clone();
            for chunk in filtered.chunks(cols) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                    for app in chunk {
                        let is_installed = matched.contains_key(&app.id);
                        let is_busy = installing_id.as_deref() == Some(app.id.as_str());
                        ui.allocate_ui_with_layout(
                            Vec2::new(card_w, 0.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_width(card_w);
                                Frame::new()
                                    .fill(p.surface)
                                    .stroke(Stroke::new(1.0, p.border_soft))
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin {
                                        left: 14,
                                        right: 14,
                                        top: 14,
                                        bottom: 12,
                                    })
                                    .show(ui, |ui| {
                                        let inner_w = (card_w - 30.0).max(120.0);
                                        ui.set_width(inner_w);
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing = Vec2::new(12.0, 0.0);
                                            let (irect, _) = ui.allocate_exact_size(
                                                Vec2::new(42.0, 42.0),
                                                Sense::hover(),
                                            );
                                            let col = parse_hex_color(&app.color).unwrap_or(p.accent);
                                            let painter = ui.painter();
                                            painter.rect_filled(irect, CornerRadius::same(9), col);
                                            let initial = app
                                                .name
                                                .chars()
                                                .next()
                                                .map(|c| c.to_uppercase().to_string())
                                                .unwrap_or_default();
                                            painter.text(
                                                irect.center(),
                                                Align2::CENTER_CENTER,
                                                initial,
                                                bold(18.0),
                                                Color32::WHITE,
                                            );
                                            ui.vertical(|ui| {
                                                ui.spacing_mut().item_spacing = Vec2::new(0.0, 3.0);
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&app.name)
                                                            .font(bold(14.0))
                                                            .color(p.text),
                                                    )
                                                    .wrap(),
                                                );
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&app.publisher)
                                                            .font(reg(11.0))
                                                            .color(p.text_muted),
                                                    )
                                                    .wrap(),
                                                );
                                            });
                                        });
                                        ui.add_space(10.0);
                                        ui.allocate_ui_with_layout(
                                            Vec2::new(inner_w, 38.0),
                                            Layout::top_down(Align::Min),
                                            |ui| {
                                                ui.set_min_height(38.0);
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&app.desc)
                                                            .font(reg(11.5))
                                                            .color(p.text_secondary),
                                                    )
                                                    .wrap(),
                                                );
                                            },
                                        );
                                        ui.add_space(8.0);
                                        if !is_busy {
                                            if let Some(up) = app_updates.get(&app.id) {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(format!(
                                                            "可更新 {} → {}",
                                                            up.current, up.available
                                                        ))
                                                        .font(bold(11.5))
                                                        .color(p.accent),
                                                    )
                                                    .wrap(),
                                                );
                                                ui.add_space(8.0);
                                            }
                                        }
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);
                                            ui.label(
                                                RichText::new(format!("{} · {}", app.category, app.size))
                                                    .font(reg(11.0))
                                                    .color(p.text_muted),
                                            );
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                if is_busy {
                                                    ui.label(
                                                        RichText::new(if is_installed {
                                                            "更新中…"
                                                        } else {
                                                            "安装中…"
                                                        })
                                                        .font(reg(11.5))
                                                        .color(p.accent),
                                                    );
                                                    ui.add(
                                                        egui::Spinner::new()
                                                            .size(12.0)
                                                            .color(p.accent),
                                                    );
                                                } else if is_installed {
                                                    let has_update = app_updates.contains_key(&app.id);
                                                    if has_update
                                                        && solid_button_enabled(
                                                            ui,
                                                            "更新",
                                                            p.accent,
                                                            &p,
                                                            !busy,
                                                        )
                                                        .clicked()
                                                    {
                                                        update_id = Some(app.id.clone());
                                                    }
                                                    if flat_button(ui, "管理", None, &p).clicked() {
                                                        manage_id = Some(app.id.clone());
                                                    }
                                                    ui.add_space(2.0);
                                                    if has_update {
                                                        ui.label(
                                                            RichText::new("可更新")
                                                                .font(bold(11.5))
                                                                .color(p.accent),
                                                        );
                                                    } else {
                                                        ui.label(
                                                            RichText::new("已安装")
                                                                .font(bold(11.5))
                                                                .color(p.success),
                                                        );
                                                    }
                                                } else {
                                                    if solid_button_enabled(
                                                        ui,
                                                        "安装",
                                                        p.accent,
                                                        &p,
                                                        !busy,
                                                    )
                                                    .clicked()
                                                    {
                                                        install_id = Some(app.id.clone());
                                                    }
                                                    if !app.homepage.is_empty()
                                                        && flat_button(ui, "官网", None, &p).clicked()
                                                    {
                                                        homepage_url = Some(app.homepage.clone());
                                                    }
                                                }
                                            });
                                        });
                                    });
                            },
                        );
                    }
                });
                ui.add_space(gap);
            }
        }

        if refresh {
            self.start_installed_scan();
            self.store_update_gen = self.store_update_gen.wrapping_add(1);
            self.store_updates_checked = false;
            self.store_notice = None;
        }
        if check_updates {
            self.start_store_update_check();
        }
        if let Some(url) = homepage_url {
            win::shell_execute("open", &url, "", "", win::SW_SHOWNORMAL);
        }
        if let Some(id) = manage_id {
            if let Some(uid) = matched.get(&id).cloned() {
                self.sw_list = Some(installed_list.clone());
                self.sw_selected = Some(uid);
                self.sw_residue = None;
                self.sw_notice = None;
                self.page = Page::Uninstall;
            }
        }
        if let Some(id) = install_id {
            if !busy {
                if let Some(app) = self.store_apps.iter().find(|a| a.id == id).cloned() {
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.store_rx = Some(rx);
                    self.store_installing = Some(app.id.clone());
                    self.store_task_text = Some(format!("正在准备安装 {}…", app.name));
                    self.store_task_progress = None;
                    self.store_notice = None;
                    store::install(app, tx);
                }
            }
        }
        if update_all && !busy {
            let mut ids: Vec<String> = self
                .store_apps
                .iter()
                .filter(|a| app_updates.contains_key(&a.id))
                .map(|a| a.id.clone())
                .collect();
            if !ids.is_empty() {
                // 队列用 pop() 从尾部取出，因此先反转以保持商店中的显示顺序。
                ids.reverse();
                self.store_update_total = ids.len();
                self.store_update_failed.clear();
                self.store_update_queue = ids;
                if let Some(next) = self.store_update_queue.pop() {
                    self.start_store_upgrade(&next);
                }
            }
        }
        if let Some(id) = update_id {
            if !busy && self.store_update_total == 0 {
                self.start_store_upgrade(&id);
            }
        }
    }

    // ======================= Uninstall page =======================

    fn poll_sw_tasks(&mut self) {
        if let Some(rx) = self.sw_task_rx.take() {
            match rx.try_recv() {
                Ok(task) => self.handle_sw_task(task),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.sw_task_rx = Some(rx);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.sw_busy = None;
                }
            }
        }
    }

    fn start_installed_scan(&mut self) {
        if self.list_scan_rx.is_some() {
            self.list_scan_pending = true;
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.list_scan_rx = Some(rx);
        std::thread::spawn(move || {
            let list = uninstall::scan_installed();
            let _ = tx.send(list);
        });
    }

    fn poll_installed_scan(&mut self) {
        let result = match &self.list_scan_rx {
            Some(rx) => rx.try_recv(),
            None => return,
        };
        match result {
            Ok(list) => {
                if let Some(sel) = &self.sw_selected {
                    if !list.iter().any(|a| &a.id == sel) {
                        self.sw_selected = None;
                    }
                }
                self.store_installed = Some(list.clone());
                self.sw_list = Some(list);
                self.list_scan_rx = None;
                if self.list_scan_pending {
                    self.list_scan_pending = false;
                    self.start_installed_scan();
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.list_scan_rx = None;
                self.list_scan_pending = false;
            }
        }
    }

    fn refresh_sw_list(&mut self) {
        self.start_installed_scan();
    }

    fn update_source(&self) -> String {
        update::effective_source(&self.cfg.UpdateSource)
    }

    fn start_update_check(&mut self) {
        if self.update_rx.is_some() {
            return;
        }
        let source = self.update_source();
        let (tx, rx) = std::sync::mpsc::channel();
        self.update_rx = Some(rx);
        self.update_busy = Some("正在检查更新…".to_string());
        self.update_notice = None;
        std::thread::spawn(move || {
            let res = update::check(&source);
            let _ = tx.send(UpdateEvent::Checked(res));
        });
    }

    fn start_update_prepare(&mut self) {
        if self.update_rx.is_some() {
            return;
        }
        let Some(info) = self.update_info.clone() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.update_rx = Some(rx);
        self.update_busy = Some(format!("正在准备更新到 v{}…", info.version));
        self.update_notice = None;
        std::thread::spawn(move || {
            let res = update::prepare(&info);
            let _ = tx.send(UpdateEvent::Prepared(res));
        });
    }

    fn poll_update(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.update_rx.take() else {
            return;
        };
        match rx.try_recv() {
            Ok(UpdateEvent::Checked(res)) => {
                self.update_busy = None;
                match res {
                    Ok(Some(info)) => {
                        self.update_notice = Some((format!("发现新版本 v{}", info.version), true));
                        self.update_info = Some(info);
                    }
                    Ok(None) => {
                        self.update_info = None;
                        self.update_notice =
                            Some((format!("当前已是最新版本（v{}）", APP_VERSION), true));
                    }
                    Err(e) => {
                        self.update_info = None;
                        self.update_notice = Some((e, false));
                    }
                }
            }
            Ok(UpdateEvent::Prepared(res)) => {
                self.update_busy = None;
                match res {
                    Ok(path) => match update::launch_installer(&path) {
                        Ok(()) => {
                            self.update_notice = Some((
                                "安装程序已启动，正在退出以完成更新…".to_string(),
                                true,
                            ));
                            self.quit_app(ctx);
                        }
                        Err(e) => self.update_notice = Some((e, false)),
                    },
                    Err(e) => self.update_notice = Some((e, false)),
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.update_rx = Some(rx);
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.update_busy = None;
                self.update_notice = Some(("更新任务意外中断".to_string(), false));
            }
        }
    }

    fn spawn_sw_scan(&mut self, app: InstalledApp) {
        if self.sw_task_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.sw_task_rx = Some(rx);
        self.sw_busy = Some(format!("正在扫描「{}」的残留文件与注册表…", app.name));
        self.sw_notice = None;
        std::thread::spawn(move || {
            let report = uninstall::scan_residues(&app);
            let _ = tx.send(SwTask::Scan(report));
        });
    }

    fn spawn_sw_uninstall(&mut self, app: InstalledApp) {
        if self.sw_task_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.sw_task_rx = Some(rx);
        self.sw_busy = Some(format!(
            "正在运行「{}」的卸载程序，请在弹出的卸载向导中完成操作…",
            app.name
        ));
        self.sw_notice = None;
        self.sw_residue = None;
        std::thread::spawn(move || {
            let result = uninstall::run_uninstall(&app);
            win::sleep_ms(800);
            let report = if result.is_ok() {
                Some(uninstall::scan_residues(&app))
            } else {
                None
            };
            let _ = tx.send(SwTask::Uninstall { result, report });
        });
    }

    fn spawn_sw_clean(&mut self) {
        if self.sw_task_rx.is_some() {
            return;
        }
        let Some(report) = &self.sw_residue else {
            return;
        };
        let items: Vec<uninstall::ResidueItem> = report
            .items
            .iter()
            .filter(|i| i.selected)
            .cloned()
            .collect();
        if items.is_empty() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.sw_task_rx = Some(rx);
        self.sw_busy = Some(format!("正在清理 {} 项残留…", items.len()));
        self.sw_notice = None;
        std::thread::spawn(move || {
            let out = uninstall::clean_residues(&items);
            let _ = tx.send(SwTask::Clean(out));
        });
    }

    fn handle_sw_task(&mut self, task: SwTask) {
        self.sw_busy = None;
        match task {
            SwTask::Scan(report) => {
                self.sw_residue = Some(report);
            }
            SwTask::Uninstall { result, report } => {
                self.refresh_sw_list();
                match result {
                    Ok(msg) => {
                        self.sw_notice = Some((
                            format!("{}。已自动扫描残留，请确认后清理。", msg),
                            true,
                        ));
                    }
                    Err(e) => {
                        self.sw_notice = Some((format!("卸载失败：{}", e), false));
                    }
                }
                if let Some(rep) = report {
                    self.sw_residue = Some(rep);
                }
            }
            SwTask::Clean(out) => {
                let mut msg = format!("已清理 {} 项", out.removed);
                if !out.pending_reboot.is_empty() {
                    msg.push_str(&format!(
                        "，{} 项仍被占用已安排在重启后自动删除",
                        out.pending_reboot.len()
                    ));
                }
                if !out.failed.is_empty() {
                    msg.push_str(&format!("，失败 {} 项", out.failed.len()));
                }
                if let Some(dir) = &out.backup_dir {
                    msg.push_str(&format!("，注册表已备份到：{}", dir));
                }
                if !out.pending_reboot.is_empty() {
                    let detail: Vec<String> = out.pending_reboot.iter().take(3).cloned().collect();
                    msg.push_str("。重启后自动删除：");
                    msg.push_str(&detail.join("；"));
                    if out.pending_reboot.len() > 3 {
                        msg.push_str(&format!(" 等 {} 项", out.pending_reboot.len()));
                    }
                }
                if !out.failed.is_empty() {
                    let detail: Vec<String> = out
                        .failed
                        .iter()
                        .take(3)
                        .map(|(path, err)| format!("{}（{}）", path, err))
                        .collect();
                    msg.push_str("。失败项：");
                    msg.push_str(&detail.join("；"));
                    if out.failed.len() > 3 {
                        msg.push_str(&format!(" 等 {} 项", out.failed.len()));
                    }
                }
                let ok = out.failed.is_empty();
                self.sw_notice = Some((msg, ok));

                if let Some(rep) = self.sw_residue.take() {
                    let ResidueReport {
                        app_id,
                        app_name,
                        still_installed,
                        items: all,
                    } = rep;
                    let cleaned: std::collections::HashSet<String> =
                        out.cleaned_paths.iter().cloned().collect();
                    let failed: std::collections::HashSet<String> =
                        out.failed.iter().map(|(path, _)| path.clone()).collect();
                    let mut items = Vec::new();
                    for mut it in all {
                        if it.selected && cleaned.contains(&it.display) {
                            continue;
                        }
                        if it.selected && failed.contains(&it.display) {
                            it.selected = false;
                            items.push(it);
                            continue;
                        }
                        if !it.selected {
                            items.push(it);
                        }
                    }
                    self.sw_residue = Some(ResidueReport {
                        app_id,
                        app_name,
                        still_installed,
                        items,
                    });
                }
                self.refresh_sw_list();
            }
        }
    }

    fn bench_cpu_name(&self) -> String {
        self.cpuz
            .as_ref()
            .map(|c| c.cpu.name.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "未知处理器".to_string())
    }

    fn live_cpu_temp(&self) -> Option<f32> {
        let snap = self.snapshot.as_ref()?;
        snap.temps
            .iter()
            .filter(|t| t.group == "CPU")
            .filter_map(|t| t.value)
            .filter(|v| *v >= 5.0 && *v <= 120.0)
            .fold(None, |acc: Option<f32>, v| Some(acc.map(|a| a.max(v)).unwrap_or(v)))
    }

    fn live_max_fan(&self) -> Option<f32> {
        let snap = self.snapshot.as_ref()?;
        snap.fans
            .iter()
            .filter_map(|f| f.value)
            .filter(|v| *v > 0.0 && *v < 20000.0)
            .fold(None, |acc: Option<f32>, v| Some(acc.map(|a| a.max(v)).unwrap_or(v)))
    }

    fn track_bench_peaks(&mut self) {
        if self.bench_rx.is_none() {
            return;
        }
        if let Some(v) = self.live_cpu_temp() {
            self.bench_peak_temp = Some(self.bench_peak_temp.map(|a| a.max(v)).unwrap_or(v));
        }
        if let Some(v) = self.live_max_fan() {
            self.bench_peak_fan = Some(self.bench_peak_fan.map(|a| a.max(v)).unwrap_or(v));
        }
    }

    fn poll_bench(&mut self) {
        let mut events = Vec::new();
        if let Some(rx) = &self.bench_rx {
            while let Ok(ev) = rx.try_recv() {
                events.push(ev);
            }
        }
        for ev in events {
            match ev {
                BenchEvent::Stage { stage, progress } => {
                    let idx = stage.index();
                    for p in self.bench_stage_progress.iter_mut().take(idx) {
                        *p = 1.0;
                    }
                    if let Some(cur) = self.bench_stage {
                        if cur != stage && cur.index() < idx {
                            self.bench_stage_progress[cur.index()] = 1.0;
                        }
                    }
                    self.bench_stage_progress[idx] =
                        self.bench_stage_progress[idx].max(progress.clamp(0.0, 0.99));
                    self.bench_stage = Some(stage);
                }
                BenchEvent::Done(mut report) => {
                    for p in self.bench_stage_progress.iter_mut() {
                        *p = 1.0;
                    }
                    report.peak_cpu_temp = self.bench_peak_temp;
                    report.peak_fan_rpm = self.bench_peak_fan;
                    self.bench_history.insert(0, report.clone());
                    self.bench_history.truncate(30);
                    let _ = bench::save_history(&self.bench_history);
                    self.bench_selected = 0;
                    self.bench_rx = None;
                    self.bench_stage = None;
                    self.bench_started = None;
                    self.bench_notice = Some((format!("跑分完成：综合 {} 分", report.total_score), true));
                }
                BenchEvent::Failed(err) => {
                    self.bench_rx = None;
                    self.bench_stage = None;
                    self.bench_started = None;
                    self.bench_notice = Some((format!("跑分失败：{}", err), false));
                }
            }
        }
    }

    fn start_bench(&mut self) {
        if self.bench_rx.is_some() {
            return;
        }
        if self.bench_drives.is_empty() {
            self.bench_drives = bench::fixed_drives();
        }
        if self.bench_drives.is_empty() {
            self.bench_notice = Some(("未检测到可测试的本地磁盘。".to_string(), false));
            return;
        }
        self.bench_drive_sel = self.bench_drive_sel.min(self.bench_drives.len() - 1);
        let drive = self.bench_drives[self.bench_drive_sel].clone();
        let disk_model = self
            .disks
            .as_ref()
            .and_then(|list| {
                list.iter()
                    .find(|d| {
                        d.letters
                            .split_whitespace()
                            .any(|x| x.eq_ignore_ascii_case(&drive))
                            || d.letters.to_uppercase().contains(&drive.to_uppercase())
                    })
                    .map(|d| d.model.clone())
            })
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "未知磁盘".to_string());
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
        let env = bench::BenchEnv {
            cpu_name: self.bench_cpu_name(),
            cores,
            total_memory: self.sysinfo.total_memory.clone(),
            drive,
            disk_model,
        };
        self.bench_stage_progress = [0.0; 10];
        self.bench_stage = None;
        self.bench_started = Some(Instant::now());
        self.bench_peak_temp = None;
        self.bench_peak_fan = None;
        self.bench_notice = None;
        self.bench_clear_ask = false;
        self.bench_rx = Some(bench::spawn(env));
    }

    fn render_bench_page(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let running = self.bench_rx.is_some();
        let history = self.bench_history.clone();
        if self.bench_selected >= history.len() {
            self.bench_selected = history.len().saturating_sub(1);
        }
        let selected = history.get(self.bench_selected).cloned();
        let right = if running {
            "正在跑分…".to_string()
        } else if history.is_empty() {
            "暂无历史记录".to_string()
        } else {
            format!("历史 {} 次", history.len())
        };
        self.render_header(
            ui,
            "性能跑分",
            "CPU 单核/多核 · GPU 算力/显存 · 内存带宽/延迟 · 硬盘读写 · 本地综合评分",
            &right,
        );
        ui.add_space(14.0);

        if let Some((msg, ok)) = self.bench_notice.clone() {
            let (fill, stroke, fg) = if ok {
                (p.surface_alt, p.success, p.text)
            } else {
                (p.warn_soft, p.danger, p.danger)
            };
            Frame::new()
                .fill(fill)
                .stroke(Stroke::new(1.0, stroke))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin {
                    left: 12,
                    right: 12,
                    top: 9,
                    bottom: 9,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(egui::Label::new(RichText::new(msg).font(reg(12.0)).color(fg)).wrap());
                });
            ui.add_space(10.0);
        }

        if self.bench_drives.is_empty() {
            self.bench_drives = bench::fixed_drives();
        }
        if !self.bench_drives.is_empty() {
            self.bench_drive_sel = self.bench_drive_sel.min(self.bench_drives.len() - 1);
        }
        let drives = self.bench_drives.clone();
        let drive_sel = self.bench_drive_sel;
        let drive_model = drives
            .get(drive_sel)
            .map(|drive| {
                self.disks
                    .as_ref()
                    .and_then(|list| {
                        list.iter()
                            .find(|d| {
                                d.letters
                                    .split_whitespace()
                                    .any(|x| x.eq_ignore_ascii_case(drive))
                                    || d.letters.to_uppercase().contains(&drive.to_uppercase())
                            })
                            .map(|d| d.model.clone())
                    })
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "未知磁盘".to_string())
            })
            .unwrap_or_else(|| "—".to_string());
        let cpu_name = self.bench_cpu_name();
        let total_mem = self.sysinfo.total_memory.clone();
        let mut start_clicked = false;
        let mut new_drive: Option<usize> = None;

        {
            let selected_ref = selected.as_ref();
            let drives_ref = &drives;
            settings_card(ui, &p, |ui| {
                let total_str = match selected_ref {
                    Some(r) => format!("{}", r.total_score),
                    None => "--".to_string(),
                };
                let meta = match selected_ref {
                    Some(r) => format!(
                        "{} · {} 逻辑线程 · {} 内存 · {}",
                        r.cpu_name, r.cores, r.total_memory, r.time
                    ),
                    None => format!("{} · {} 内存", cpu_name, total_mem),
                };
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new("综合跑分").font(reg(11.5)).color(p.text_muted));
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&total_str)
                                    .font(bold(40.0))
                                    .color(if selected_ref.is_some() { p.accent } else { p.text_muted }),
                            );
                            ui.add_space(2.0);
                            ui.vertical(|ui| {
                                ui.add_space(10.0);
                                ui.label(RichText::new("分").font(reg(12.0)).color(p.text_secondary));
                                if running {
                                    ui.label(RichText::new("测试进行中").font(reg(10.5)).color(p.accent));
                                }
                            });
                        });
                        ui.label(RichText::new(meta).font(reg(12.0)).color(p.text_secondary));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if solid_button_sized(
                            ui,
                            if running { "正在跑分…" } else { "开始跑分" },
                            p.accent,
                            &p,
                            !running,
                            112.0,
                            36.0,
                        )
                        .clicked()
                        {
                            start_clicked = true;
                        }
                        if running {
                            ui.add(egui::Spinner::new().size(16.0).color(p.accent));
                            ui.add_space(4.0);
                        }
                    });
                });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("测试磁盘").font(reg(12.0)).color(p.text_secondary));
                    ui.add_space(4.0);
                    if drives_ref.is_empty() {
                        ui.label(RichText::new("未检测到本地磁盘").font(reg(12.0)).color(p.danger));
                    } else if drives_ref.len() > 1 {
                        let refs: Vec<&str> = drives_ref.iter().map(|s| s.as_str()).collect();
                        if let Some(idx) = segmented(ui, "bench_drive_sel", &refs, drive_sel, &p) {
                            if !running {
                                new_drive = Some(idx);
                            }
                        }
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!("· {}", drive_model))
                                .font(reg(11.0))
                                .color(p.text_muted),
                        );
                    } else {
                        ui.label(
                            RichText::new(format!("{}  ·  {}", drives_ref[0], drive_model))
                                .font(reg(12.0))
                                .color(p.text),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new("测试文件自动创建并删除 · 约 15–30 秒")
                                .font(reg(11.0))
                                .color(p.text_muted),
                        );
                    });
                });
            });
        }
        if let Some(idx) = new_drive {
            self.bench_drive_sel = idx;
        }
        if start_clicked {
            self.start_bench();
        }

        if running {
            ui.add_space(12.0);
            let elapsed = self.bench_started.map(|t| t.elapsed().as_secs_f32()).unwrap_or(0.0);
            let cpu_temp = self.live_cpu_temp();
            let fan_rpm = self.live_max_fan();
            let stage = self.bench_stage;
            let prog = self.bench_stage_progress;
            settings_card(ui, &p, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("正在测试").font(bold(13.5)).color(p.text));
                    ui.add_space(4.0);
                    ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("已用 {:.1} s", elapsed))
                                .font(reg(11.5))
                                .color(p.text_secondary),
                        );
                        if let Some(t) = cpu_temp {
                            ui.label(
                                RichText::new(format!("CPU {:.0} °C", t))
                                    .font(reg(11.5))
                                    .color(p.text_secondary),
                            );
                        }
                        if let Some(f) = fan_rpm {
                            ui.label(
                                RichText::new(format!("风扇 {:.0} RPM", f))
                                    .font(reg(11.5))
                                    .color(p.text_secondary),
                            );
                        }
                    });
                });
                ui.add_space(10.0);
                let gap = 16.0;
                let col_w = ((ui.available_width() - gap) / 2.0).max(160.0);
                for pair in BenchStage::ALL.chunks(2) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
                        for st in pair {
                            let idx = st.index();
                            let progress = prog[idx];
                            let active = stage == Some(*st);
                            let (rect, _) = ui.allocate_exact_size(Vec2::new(col_w, 34.0), Sense::hover());
                            paint_bench_stage(ui.painter(), rect, st.label(), progress, active, &p);
                        }
                    });
                    ui.add_space(6.0);
                }
            });
        }

        if let Some(r) = &selected {
            ui.add_space(12.0);
            render_bench_result_cards(ui, r, &p);
            ui.add_space(12.0);
            let rows = bench_detail_rows(r);
            settings_card(ui, &p, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("测试环境与详情").font(bold(13.5)).color(p.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new("本地归一化评分 · 仅用于同机对比与历史趋势")
                                .font(reg(11.0))
                                .color(p.text_muted),
                        );
                    });
                });
                ui.add_space(8.0);
                info_grid(ui, &p, &rows, 2, 112.0);
            });
        } else if !running {
            ui.add_space(12.0);
            settings_card(ui, &p, |ui| {
                ui.label(RichText::new("还没有跑分记录").font(bold(13.5)).color(p.text));
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "点击右上角「开始跑分」，依次测试 CPU 单核、CPU 多核、GPU 算力与显存带宽（Direct3D 11 计算着色器）、内存带宽与延迟、磁盘 256MB 顺序读写与 4K QD1 随机读写。CPU、GPU 与内存均采用多轮测试取中位数以降低偶发抖动；跑分期间会同步记录 CPU 温度与风扇转速峰值，完成后自动生成综合评分并保存到本地历史。",
                        )
                        .font(reg(12.0))
                        .color(p.text_secondary),
                    )
                    .wrap(),
                );
            });
        }

        if !history.is_empty() {
            ui.add_space(12.0);
            let mut clicked_row: Option<usize> = None;
            let mut do_clear = false;
            let mut ask_clear = false;
            let mut cancel_clear = false;
            let clear_ask = self.bench_clear_ask;
            let sel = self.bench_selected;
            settings_card(ui, &p, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("历史记录").font(bold(13.5)).color(p.text));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("共 {} 次 · 最多保留 30 次", history.len()))
                            .font(reg(11.5))
                            .color(p.text_muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !clear_ask && flat_button(ui, "清空记录", None, &p).clicked() {
                            ask_clear = true;
                        }
                    });
                });
                if clear_ask {
                    ui.add_space(8.0);
                    Frame::new()
                        .fill(p.warn_soft)
                        .stroke(Stroke::new(1.0, p.warn))
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(Margin {
                            left: 12,
                            right: 12,
                            top: 8,
                            bottom: 8,
                        })
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("确认清空全部历史跑分记录？此操作不可恢复。")
                                        .font(reg(12.0))
                                        .color(p.text),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if solid_button_enabled(ui, "确认清空", p.danger, &p, true).clicked() {
                                        do_clear = true;
                                    }
                                    ui.add_space(4.0);
                                    if flat_button(ui, "取消", None, &p).clicked() {
                                        cancel_clear = true;
                                    }
                                });
                            });
                        });
                }
                ui.add_space(10.0);
                bench_history_table(ui, &p, &history, sel, &mut clicked_row);
            });
            if let Some(i) = clicked_row {
                self.bench_selected = i;
                self.bench_clear_ask = false;
            }
            if ask_clear {
                self.bench_clear_ask = true;
            }
            if cancel_clear {
                self.bench_clear_ask = false;
            }
            if do_clear {
                self.bench_history.clear();
                self.bench_selected = 0;
                self.bench_clear_ask = false;
                let _ = bench::save_history(&self.bench_history);
                self.bench_notice = Some(("已清空跑分历史记录".to_string(), true));
            }
        }

        ui.add_space(10.0);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "提示：跑分期间请保持电源接通并关闭其他高负载程序；测试文件会在所选磁盘临时创建（系统盘使用用户临时目录）并在测试结束后自动删除，评分不联网上传。",
                )
                .font(reg(11.0))
                .color(p.text_muted),
            )
            .wrap(),
        );
    }

    fn render_uninstall_page(&mut self, ui: &mut Ui) {
        let p = self.palette;
        if self.sw_list.is_none() && self.list_scan_rx.is_none() {
            self.start_installed_scan();
        }
        let apps = self.sw_list.clone().unwrap_or_default();
        let query = self.sw_search.trim().to_lowercase();
        let mut filtered: Vec<&InstalledApp> = apps
            .iter()
            .filter(|a| {
                query.is_empty()
                    || a.name.to_lowercase().contains(&query)
                    || a.publisher.to_lowercase().contains(&query)
                    || a.version.to_lowercase().contains(&query)
            })
            .collect();
        match self.sw_sort {
            1 => filtered.sort_by(|a, b| {
                b.size_kb
                    .cmp(&a.size_kb)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            }),
            2 => filtered.sort_by(|a, b| {
                b.install_date
                    .cmp(&a.install_date)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            }),
            _ => {}
        }
        let count_text = if self.sw_list.is_none() && self.list_scan_rx.is_some() {
            "正在扫描已安装软件…".to_string()
        } else {
            format!("已安装 {} 个软件", apps.len())
        };
        self.render_header(
            ui,
            "软件卸载",
            "查看已安装软件 · 调用自带卸载程序 · 扫描并清理残留文件与注册表",
            &count_text,
        );
        ui.add_space(14.0);

        if let Some(busy) = self.sw_busy.clone() {
            Frame::new()
                .fill(p.accent_soft)
                .stroke(Stroke::new(1.0, p.accent))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin {
                    left: 12,
                    right: 12,
                    top: 9,
                    bottom: 9,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                        ui.add(
                            egui::Label::new(RichText::new(busy).font(reg(12.0)).color(p.text))
                                .wrap(),
                        );
                    });
                });
            ui.add_space(10.0);
        }
        if let Some((msg, ok)) = self.sw_notice.clone() {
            let (fill, stroke, fg) = if ok {
                (p.surface_alt, p.success, p.text)
            } else {
                (p.warn_soft, p.danger, p.danger)
            };
            Frame::new()
                .fill(fill)
                .stroke(Stroke::new(1.0, stroke))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin {
                    left: 12,
                    right: 12,
                    top: 9,
                    bottom: 9,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(egui::Label::new(RichText::new(msg).font(reg(12.0)).color(fg)).wrap());
                });
            ui.add_space(10.0);
        }

        let busy_now = self.sw_task_rx.is_some();
        let mut refresh = false;
        let mut confirm_uninstall: Option<InstalledApp> = None;
        let mut scan_app: Option<InstalledApp> = None;
        let mut select_id: Option<String> = None;

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
            Frame::new()
                .fill(p.surface_alt)
                .stroke(Stroke::new(1.0, p.border_soft))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin {
                    left: 10,
                    right: 10,
                    top: 5,
                    bottom: 5,
                })
                .show(ui, |ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.sw_search)
                            .frame(false)
                            .font(reg(12.5))
                            .text_color(p.text)
                            .hint_text(
                                RichText::new("搜索软件名称、发布者或版本…")
                                    .font(reg(12.0))
                                    .color(p.text_muted),
                            )
                            .desired_width(240.0),
                    );
                });
            if flat_button(ui, "刷新列表", None, &p).clicked() {
                refresh = true;
            }
            if self.list_scan_rx.is_some() {
                ui.add(egui::Spinner::new().size(12.0).color(p.accent));
            }
            ui.add_space(6.0);
            ui.label(RichText::new("排序").font(reg(11.5)).color(p.text_muted));
            if let Some(idx) = segmented(ui, "sw_sort_seg", &["名称", "大小", "日期"], self.sw_sort, &p) {
                self.sw_sort = idx;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("显示 {} / {}", filtered.len(), apps.len()))
                        .font(reg(11.5))
                        .color(p.text_muted),
                );
            });
        });
        ui.add_space(10.0);

        Frame::new()
            .fill(p.surface)
            .stroke(Stroke::new(1.0, p.border_soft))
            .corner_radius(CornerRadius::same(4))
            .show(ui, |ui| {
                let card_w = ui.available_width();
                let pad = 14.0;
                let btn_w = 62.0;
                let gutter = 12.0;
                let usable = (card_w - pad * 2.0 - btn_w - 12.0).max(320.0);
                let w_name = usable * 0.34;
                let w_pub = usable * 0.22;
                let w_ver = usable * 0.15;
                let w_size = usable * 0.12;
                let w_date = (usable - w_name - w_pub - w_ver - w_size).max(60.0);

                let (hrect, _) = ui.allocate_exact_size(Vec2::new(card_w, 34.0), Sense::hover());
                {
                    let painter = ui.painter();
                    let ty = hrect.center().y;
                    let mut x = hrect.left() + pad;
                    painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, "软件名称", bold(11.5), p.text_secondary);
                    x += w_name;
                    painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, "发布者", bold(11.5), p.text_secondary);
                    x += w_pub;
                    painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, "版本", bold(11.5), p.text_secondary);
                    x += w_ver;
                    painter.text(Pos2::new(x + w_size - gutter, ty), Align2::RIGHT_CENTER, "大小", bold(11.5), p.text_secondary);
                    x += w_size;
                    painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, "安装日期", bold(11.5), p.text_secondary);
                    painter.text(Pos2::new(hrect.right() - pad - btn_w / 2.0, ty), Align2::CENTER_CENTER, "操作", bold(11.5), p.text_secondary);
                    painter.line_segment(
                        [
                            Pos2::new(hrect.left(), hrect.bottom() - 0.5),
                            Pos2::new(hrect.right(), hrect.bottom() - 0.5),
                        ],
                        Stroke::new(1.0, p.border_soft),
                    );
                }

                if filtered.is_empty() {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(card_w, 80.0), Sense::hover());
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        if apps.is_empty() && self.list_scan_rx.is_some() {
                            "正在扫描已安装软件…"
                        } else if apps.is_empty() {
                            "未读取到已安装软件。"
                        } else {
                            "没有匹配的软件。"
                        },
                        reg(12.0),
                        p.text_muted,
                    );
                } else {
                    ScrollArea::vertical()
                        .id_salt("sw_list_scroll")
                        .max_height(350.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);
                            for app in &filtered {
                                let selected = self.sw_selected.as_deref() == Some(app.id.as_str());
                                let (rect, row_resp) =
                                    ui.allocate_exact_size(Vec2::new(card_w, 34.0), Sense::click());
                                if selected {
                                    ui.painter().rect_filled(rect, 0, p.selection);
                                } else if row_resp.hovered() {
                                    ui.painter().rect_filled(rect, 0, p.surface_hover);
                                }
                                let painter = ui.painter().clone();
                                let ty = rect.center().y;
                                let mut x = rect.left() + pad;
                                let name = elide(ui, &app.name, bold(12.0), w_name - gutter);
                                painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, name, bold(12.0), p.text);
                                x += w_name;
                                let pub_text = if app.publisher.is_empty() {
                                    "—".to_string()
                                } else {
                                    app.publisher.clone()
                                };
                                let pub_el = elide(ui, &pub_text, reg(11.5), w_pub - gutter);
                                painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, pub_el, reg(11.5), p.text_secondary);
                                x += w_pub;
                                let ver_text = if app.version.is_empty() {
                                    "—".to_string()
                                } else {
                                    app.version.clone()
                                };
                                let ver_el = elide(ui, &ver_text, reg(11.5), w_ver - gutter);
                                painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, ver_el, reg(11.5), p.text_secondary);
                                x += w_ver;
                                let size_text = if app.size_kb > 0 {
                                    crate::hw::smart::fmt_bytes(app.size_kb * 1024)
                                } else {
                                    "—".to_string()
                                };
                                painter.text(Pos2::new(x + w_size - gutter, ty), Align2::RIGHT_CENTER, size_text, reg(11.5), p.text_secondary);
                                x += w_size;
                                let date_text = if app.install_date.is_empty() {
                                    "—".to_string()
                                } else {
                                    app.install_date.clone()
                                };
                                let date_el = elide(ui, &date_text, reg(11.5), w_date - 4.0);
                                painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, date_el, reg(11.5), p.text_muted);

                                let btn_rect = Rect::from_min_size(
                                    Pos2::new(rect.right() - pad - btn_w, ty - 12.0),
                                    Vec2::new(btn_w, 24.0),
                                );
                                let btn_resp = ui.interact(
                                    btn_rect,
                                    ui.id().with(("sw_un_btn", app.id.as_str())),
                                    Sense::click(),
                                );
                                let enabled = !busy_now && uninstall::uninstall_command(app).is_some();
                                let (bbg, bborder, bfg) = if !enabled {
                                    (Color32::TRANSPARENT, p.border_soft, p.text_muted)
                                } else if btn_resp.hovered() {
                                    (p.danger, p.danger, Color32::WHITE)
                                } else {
                                    (Color32::TRANSPARENT, p.danger, p.danger)
                                };
                                if bbg != Color32::TRANSPARENT {
                                    painter.rect_filled(btn_rect, CornerRadius::same(3), bbg);
                                }
                                painter.rect_stroke(
                                    btn_rect,
                                    CornerRadius::same(3),
                                    Stroke::new(1.0, bborder),
                                    StrokeKind::Inside,
                                );
                                painter.text(btn_rect.center(), Align2::CENTER_CENTER, "卸载", reg(11.5), bfg);
                                if enabled && btn_resp.hovered() {
                                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                }
                                if enabled && btn_resp.clicked() {
                                    confirm_uninstall = Some((*app).clone());
                                }
                                if row_resp.clicked() && !btn_resp.hovered() && !btn_resp.clicked() {
                                    select_id = Some(app.id.clone());
                                }
                            }
                        });
                }
            });

        let selected_app = self
            .sw_selected
            .as_ref()
            .and_then(|id| apps.iter().find(|a| &a.id == id))
            .cloned();
        if let Some(app) = selected_app {
            ui.add_space(12.0);
            settings_card(ui, &p, |ui| {
                let can_un = !busy_now && uninstall::uninstall_command(&app).is_some();
                ui.horizontal(|ui| {
                    let title_w = (ui.available_width() - 250.0).max(140.0);
                    let title = elide(ui, &app.name, bold(14.0), title_w);
                    ui.label(RichText::new(title).font(bold(14.0)).color(p.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if solid_button_enabled(ui, "卸载软件", p.danger, &p, can_un).clicked() {
                            confirm_uninstall = Some(app.clone());
                        }
                        ui.add_space(8.0);
                        if flat_button(ui, "扫描残留", None, &p).clicked() && !busy_now {
                            scan_app = Some(app.clone());
                        }
                    });
                });
                ui.add_space(8.0);
                let cmd_display = uninstall::uninstall_command(&app)
                    .map(|c| c.display)
                    .unwrap_or_else(|| "未提供卸载命令".to_string());
                let loc = {
                    let raw = app.install_location.trim().trim_matches('"');
                    if raw.is_empty() {
                        "—".to_string()
                    } else {
                        uninstall::expand_env(raw)
                    }
                };
                let size = if app.size_kb > 0 {
                    crate::hw::smart::fmt_bytes(app.size_kb * 1024)
                } else {
                    "—".to_string()
                };
                let rows = vec![
                    ("版本", if app.version.is_empty() { "—".to_string() } else { app.version.clone() }),
                    ("发布者", if app.publisher.is_empty() { "—".to_string() } else { app.publisher.clone() }),
                    ("安装位置", loc),
                    ("安装日期", if app.install_date.is_empty() { "—".to_string() } else { app.install_date.clone() }),
                    ("占用空间", size),
                    ("卸载命令", cmd_display),
                    (if cfg!(windows) { "注册表位置" } else { "软件包来源" }, app.reg_path.clone()),
                ];
                info_rows(ui, &p, &rows);
            });
        }

        if let Some(mut report) = self.sw_residue.take() {
            ui.add_space(12.0);
            let mut do_clean = false;
            settings_card(ui, &p, |ui| {
                let strong_cnt = report.items.iter().filter(|i| i.strong).count();
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("残留扫描结果 · {}", report.app_name))
                            .font(bold(13.5))
                            .color(p.text),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(format!(
                            "共 {} 项，强匹配 {} 项",
                            report.items.len(),
                            strong_cnt
                        ))
                        .font(reg(11.5))
                        .color(p.text_muted),
                    );
                });
                ui.add_space(4.0);
                if report.still_installed {
                    ui.add(
                        egui::Label::new(
                            RichText::new("该软件仍在已安装列表中，默认不勾选任何项；请先完成卸载，再清理残留。")
                                .font(reg(11.5))
                                .color(p.warn),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0);
                }
                if report.items.is_empty() {
                    ui.label(
                        RichText::new("未发现残留文件、快捷方式或注册表项。")
                            .font(reg(12.0))
                            .color(p.text_secondary),
                    );
                    return;
                }
                let selected_count = report.items.iter().filter(|i| i.selected).count();
                let selected_bytes: u64 = report
                    .items
                    .iter()
                    .filter(|i| i.selected)
                    .map(|i| i.size_bytes)
                    .sum();
                ui.horizontal(|ui| {
                    if flat_button(ui, "全选", None, &p).clicked() {
                        for it in report.items.iter_mut() {
                            it.selected = true;
                        }
                    }
                    if flat_button(ui, "取消全选", None, &p).clicked() {
                        for it in report.items.iter_mut() {
                            it.selected = false;
                        }
                    }
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "已选 {} 项 · 约 {}",
                            selected_count,
                            crate::hw::smart::fmt_bytes(selected_bytes)
                        ))
                        .font(reg(11.5))
                        .color(p.text_secondary),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if solid_button_enabled(
                            ui,
                            "清理选中项",
                            p.danger,
                            &p,
                            !busy_now && selected_count > 0,
                        )
                        .clicked()
                        {
                            do_clean = true;
                        }
                    });
                });
                ui.add_space(6.0);
                ScrollArea::vertical()
                    .id_salt("sw_residue_scroll")
                    .max_height(260.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 6.0);
                        for it in report.items.iter_mut() {
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut it.selected, "");
                                let tag_color = match it.kind {
                                    "文件夹" => p.accent,
                                    "注册表" => p.warn,
                                    _ => p.success,
                                };
                                ui.label(
                                    RichText::new(format!("[{}]", it.kind))
                                        .font(reg(11.0))
                                        .color(tag_color),
                                );
                                let avail = (ui.available_width() - 8.0).max(120.0);
                                ui.vertical(|ui| {
                                    ui.set_width(avail);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&it.display)
                                                .font(reg(11.5))
                                                .color(p.text),
                                        )
                                        .wrap(),
                                    );
                                    let mut meta = it.reason.clone();
                                    if it.size_bytes > 0 {
                                        meta.push_str(&format!(
                                            " · {}",
                                            crate::hw::smart::fmt_bytes(it.size_bytes)
                                        ));
                                    }
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(meta).font(reg(10.5)).color(p.text_muted),
                                        )
                                        .wrap(),
                                    );
                                });
                            });
                        }
                    });
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        RichText::new("删除注册表项前会自动导出 .reg 备份到配置目录的 uninstall_backups 文件夹；被占用的文件会保留并提示失败原因。")
                            .font(reg(11.0))
                            .color(p.text_muted),
                    )
                    .wrap(),
                );
            });
            self.sw_residue = Some(report);
            if do_clean {
                self.sw_confirm = Some(SwConfirm::Clean);
            }
        } else {
            ui.add_space(12.0);
            settings_card(ui, &p, |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new("选择上方任一软件可查看详情；点击「卸载」调用自带卸载程序，卸载后自动扫描残留。「扫描残留」可对当前选中软件手动检查残留。")
                            .font(reg(11.5))
                            .color(p.text_muted),
                    )
                    .wrap(),
                );
            });
        }

        if refresh && !busy_now {
            self.refresh_sw_list();
            self.sw_notice = None;
        }
        if let Some(id) = select_id {
            self.sw_selected = Some(id);
        }
        if let Some(app) = confirm_uninstall {
            self.sw_confirm = Some(SwConfirm::Uninstall(app));
        }
        if let Some(app) = scan_app {
            self.spawn_sw_scan(app);
        }
    }

    fn render_uninstall_modal(&mut self, ctx: &egui::Context) {
        let Some(confirm) = self.sw_confirm.clone() else {
            return;
        };
        let p = self.palette;
        let mut open = true;
        let mut cancel = false;
        let mut confirmed = false;
        let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let title = match confirm {
            SwConfirm::Uninstall(_) => "确认卸载软件",
            SwConfirm::Clean => "确认清理残留",
        };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(540.0)
            .open(&mut open)
            .show(ctx, |ui| {
                match &confirm {
                    SwConfirm::Uninstall(app) => {
                        ui.label(
                            RichText::new(format!("确定要卸载「{}」吗？", app.name))
                                .font(bold(15.0))
                                .color(p.text),
                        );
                        ui.add_space(8.0);
                        let cmd = uninstall::uninstall_command(app)
                            .map(|c| c.display)
                            .unwrap_or_else(|| "—".to_string());
                        let rows = vec![
                            ("发布者", if app.publisher.is_empty() { "—".to_string() } else { app.publisher.clone() }),
                            ("版本", if app.version.is_empty() { "—".to_string() } else { app.version.clone() }),
                            ("卸载命令", cmd),
                        ];
                        info_rows(ui, &p, &rows);
                        ui.add_space(10.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new("将调用软件自带的卸载程序，请在弹出的向导中完成卸载。卸载结束后会自动扫描残留文件与注册表项，供你确认后再清理。")
                                    .font(reg(12.0))
                                    .color(p.text_secondary),
                            )
                            .wrap(),
                        );
                    }
                    SwConfirm::Clean => {
                        let count = self
                            .sw_residue
                            .as_ref()
                            .map(|r| r.items.iter().filter(|i| i.selected).count())
                            .unwrap_or(0);
                        let bytes: u64 = self
                            .sw_residue
                            .as_ref()
                            .map(|r| {
                                r.items
                                    .iter()
                                    .filter(|i| i.selected)
                                    .map(|i| i.size_bytes)
                                    .sum()
                            })
                            .unwrap_or(0);
                        ui.label(
                            RichText::new(format!("确定要删除选中的 {} 项残留吗？", count))
                                .font(bold(15.0))
                                .color(p.text),
                        );
                        ui.add_space(8.0);
                        if let Some(rep) = &self.sw_residue {
                            let mut shown = 0;
                            for it in rep.items.iter().filter(|i| i.selected).take(8) {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("• [{}] {}", it.kind, it.display))
                                            .font(reg(11.5))
                                            .color(p.text_secondary),
                                    )
                                    .wrap(),
                                );
                                shown += 1;
                            }
                            if count > shown {
                                ui.label(
                                    RichText::new(format!("… 以及其他 {} 项", count - shown))
                                        .font(reg(11.5))
                                        .color(p.text_muted),
                                );
                            }
                        }
                        ui.add_space(8.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "将永久删除以上文件/文件夹与注册表项（约 {}）。删除注册表项前会自动导出备份到配置目录的 uninstall_backups 文件夹，可双击 .reg 文件恢复。",
                                    crate::hw::smart::fmt_bytes(bytes)
                                ))
                                .font(reg(12.0))
                                .color(p.warn),
                            )
                            .wrap(),
                        );
                    }
                }
                ui.add_space(14.0);
                ui.separator();
                ui.add_space(6.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = match confirm {
                        SwConfirm::Uninstall(_) => "确认卸载",
                        SwConfirm::Clean => "确认清理",
                    };
                    if solid_button_enabled(ui, label, p.danger, &p, true).clicked() {
                        confirmed = true;
                    }
                    ui.add_space(8.0);
                    if flat_button(ui, "取消", None, &p).clicked() {
                        cancel = true;
                    }
                });
            });
        if !open || cancel || esc {
            self.sw_confirm = None;
            return;
        }
        if confirmed {
            self.sw_confirm = None;
            match confirm {
                SwConfirm::Uninstall(app) => self.spawn_sw_uninstall(app),
                SwConfirm::Clean => self.spawn_sw_clean(),
            }
        }
    }

    // ======================= Startup page =======================

    fn render_startup_page(&mut self, ui: &mut Ui) {
        let p = self.palette;
        if self.startup_list.is_none() {
            self.startup_list = Some(startup::scan());
        }
        let items = self.startup_list.clone().unwrap_or_default();
        let enabled_count = items.iter().filter(|i| i.enabled).count();
        let count_text = format!("共 {} 项 · 已启用 {} 项", items.len(), enabled_count);
        self.render_header(
            ui,
            "开机启动",
            "管理登录 Windows 时自动运行的程序 · 支持启用、禁用与删除启动项",
            &count_text,
        );
        ui.add_space(14.0);

        let mut self_toggle: Option<bool> = None;
        let auto_on = self.auto_start;
        let auto_err = self.auto_start_error.clone();
        settings_card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("飞火流星 开机自启").font(bold(13.5)).color(p.text));
                    ui.add_space(3.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new("登录 Windows 后延迟 3 秒以管理员权限自动启动本程序（计划任务方式，不占用注册表 Run 键）。")
                                .font(reg(11.5))
                                .color(p.text_secondary),
                        )
                        .wrap(),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let selected = if auto_on { 1 } else { 0 };
                    if let Some(idx) =
                        segmented(ui, "startup_self_seg", &["关闭", "开启"], selected, &p)
                    {
                        self_toggle = Some(idx == 1);
                    }
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(if auto_on { "已开启" } else { "已关闭" })
                            .font(reg(11.5))
                            .color(if auto_on { p.success } else { p.text_muted }),
                    );
                });
            });
            if let Some(err) = &auto_err {
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(RichText::new(err).font(reg(11.5)).color(p.danger)).wrap(),
                );
            }
        });
        if let Some(on) = self_toggle {
            match win::set_auto_start(on) {
                Ok(()) => {
                    self.auto_start = on;
                    self.auto_start_error = None;
                    self.startup_notice = Some((
                        if on {
                            "已开启飞火流星开机自启".to_string()
                        } else {
                            "已关闭飞火流星开机自启".to_string()
                        },
                        true,
                    ));
                }
                Err(e) => {
                    self.auto_start_error = Some(e.clone());
                    self.startup_notice = Some((e, false));
                }
            }
        }
        ui.add_space(12.0);

        if let Some((msg, ok)) = self.startup_notice.clone() {
            let (fill, stroke, fg) = if ok {
                (p.surface_alt, p.success, p.text)
            } else {
                (p.warn_soft, p.danger, p.danger)
            };
            Frame::new()
                .fill(fill)
                .stroke(Stroke::new(1.0, stroke))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin {
                    left: 12,
                    right: 12,
                    top: 9,
                    bottom: 9,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(egui::Label::new(RichText::new(msg).font(reg(12.0)).color(fg)).wrap());
                });
            ui.add_space(12.0);
        }

        let mut refresh = false;
        let mut toggle_req: Option<(startup::StartupItem, bool)> = None;
        let mut delete_req: Option<startup::StartupItem> = None;
        let items_for_card = items.clone();
        settings_card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("系统启动项").font(bold(13.5)).color(p.text));
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!(
                        "共 {} 项 · 已启用 {} 项",
                        items_for_card.len(),
                        items_for_card.iter().filter(|i| i.enabled).count()
                    ))
                    .font(reg(11.5))
                    .color(p.text_muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if flat_button(ui, "刷新列表", None, &p).clicked() {
                        refresh = true;
                    }
                });
            });
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    RichText::new("数据来自注册表 Run 键（当前用户 / 所有用户 / 32 位）和启动文件夹。禁用采用 Windows 原生启动项审批机制，不会删除原始条目；删除会移除对应注册表值或启动文件。")
                        .font(reg(11.5))
                        .color(p.text_muted),
                )
                .wrap(),
            );
            ui.add_space(10.0);
            if items_for_card.is_empty() {
                ui.label(RichText::new("未发现开机启动项。").font(reg(12.0)).color(p.text_muted));
            }
            for item in &items_for_card {
                let dot_col = if item.enabled { p.success } else { p.text_muted };
                Frame::new()
                    .fill(p.surface_alt)
                    .stroke(Stroke::new(1.0, p.border_soft))
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(Margin {
                        left: 12,
                        right: 12,
                        top: 9,
                        bottom: 9,
                    })
                    .show(ui, |ui| {
                        let row_w = ui.available_width();
                        ui.set_width(row_w);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
                            let (dot_rect, _) =
                                ui.allocate_exact_size(Vec2::new(8.0, 22.0), Sense::hover());
                            ui.painter().circle_filled(dot_rect.center(), 3.5, dot_col);
                            let right_w = 228.0;
                            let left_w = (row_w - right_w - 24.0).max(160.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(left_w, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_width(left_w);
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);
                                        let name = elide(ui, &item.name, bold(13.0), (left_w - 140.0).max(60.0));
                                        ui.label(
                                            RichText::new(name)
                                                .font(bold(13.0))
                                                .color(if item.enabled { p.text } else { p.text_secondary }),
                                        );
                                        source_pill(
                                            ui,
                                            &format!("{} · {}", item.source.scope(), item.source.kind()),
                                            &p,
                                        );
                                    });
                                    ui.add_space(2.0);
                                    let cmd = elide(ui, &item.command, reg(11.0), left_w);
                                    ui.label(RichText::new(cmd).font(reg(11.0)).color(p.text_muted));
                                },
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(6.0, 0.0);
                                if danger_flat_button(ui, "删除", &p).clicked() {
                                    delete_req = Some(item.clone());
                                }
                                let selected = if item.enabled { 1 } else { 0 };
                                if let Some(idx) = segmented(
                                    ui,
                                    ("startup_toggle", &item.id),
                                    &["关闭", "开启"],
                                    selected,
                                    &p,
                                ) {
                                    let want = idx == 1;
                                    if want != item.enabled {
                                        toggle_req = Some((item.clone(), want));
                                    }
                                }
                                ui.label(
                                    RichText::new(if item.enabled { "已启用" } else { "已禁用" })
                                        .font(reg(11.0))
                                        .color(if item.enabled { p.success } else { p.text_muted }),
                                );
                            });
                        });
                    });
                ui.add_space(6.0);
            }
        });

        if refresh {
            self.startup_list = Some(startup::scan());
            self.startup_notice = None;
        }
        if let Some((item, want)) = toggle_req {
            match startup::set_enabled(&item, want) {
                Ok(()) => {
                    self.startup_list = Some(startup::scan());
                    self.startup_notice = Some((
                        format!(
                            "已{}启动项「{}」",
                            if want { "启用" } else { "禁用" },
                            item.name
                        ),
                        true,
                    ));
                }
                Err(e) => {
                    self.startup_notice = Some((e, false));
                }
            }
        }
        if let Some(item) = delete_req {
            self.startup_confirm = Some(item);
        }
    }

    fn render_startup_modal(&mut self, ctx: &egui::Context) {
        let Some(item) = self.startup_confirm.clone() else {
            return;
        };
        let p = self.palette;
        let mut open = true;
        let mut cancel = false;
        let mut confirmed = false;
        let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        egui::Window::new("确认删除启动项")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(520.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!("确定要删除启动项「{}」吗？", item.name))
                        .font(bold(15.0))
                        .color(p.text),
                );
                ui.add_space(8.0);
                let rows = vec![
                    (
                        "来源",
                        format!("{} · {}", item.source.scope(), item.source.kind()),
                    ),
                    ("名称", item.name.clone()),
                    ("启动命令", item.command.clone()),
                ];
                info_rows(ui, &p, &rows);
                ui.add_space(10.0);
                ui.add(
                    egui::Label::new(
                        RichText::new("此操作仅移除开机启动项，不会卸载对应软件。注册表项将删除对应的 Run 值，启动文件夹中的文件将被删除，操作不可撤销。")
                            .font(reg(12.0))
                            .color(p.warn),
                    )
                    .wrap(),
                );
                ui.add_space(14.0);
                ui.separator();
                ui.add_space(6.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if solid_button_enabled(ui, "确认删除", p.danger, &p, true).clicked() {
                        confirmed = true;
                    }
                    ui.add_space(8.0);
                    if flat_button(ui, "取消", None, &p).clicked() {
                        cancel = true;
                    }
                });
            });
        if !open || cancel || esc {
            self.startup_confirm = None;
            return;
        }
        if confirmed {
            self.startup_confirm = None;
            match startup::delete(&item) {
                Ok(()) => {
                    self.startup_list = Some(startup::scan());
                    self.startup_notice =
                        Some((format!("已删除启动项「{}」", item.name), true));
                }
                Err(e) => {
                    self.startup_list = Some(startup::scan());
                    self.startup_notice = Some((e, false));
                }
            }
        }
    }

    // ======================= Junk cleaner page =======================

    fn start_junk_scan(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.junk_rx = Some(rx);
        self.junk_cats.clear();
        self.junk_scanned = false;
        self.junk_busy = Some("正在扫描系统垃圾…".to_string());
        self.junk_progress = None;
        junk::scan(tx);
    }

    fn poll_junk_tasks(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.junk_rx.take() else {
            return;
        };
        let mut keep = true;
        loop {
            match rx.try_recv() {
                Ok(junk::JunkEvent::Category(cat)) => {
                    if let Some(pos) = self.junk_cats.iter().position(|c| c.kind == cat.kind) {
                        self.junk_cats[pos] = cat;
                    } else {
                        self.junk_cats.push(cat);
                    }
                    self.junk_cats.sort_by_key(|c| c.kind.index());
                }
                Ok(junk::JunkEvent::ScanDone) => {
                    self.junk_scanned = true;
                    self.junk_busy = None;
                    self.junk_progress = None;
                    keep = false;
                    break;
                }
                Ok(junk::JunkEvent::Progress { text, done, total }) => {
                    self.junk_busy = Some(text);
                    self.junk_progress = Some(if total > 0 {
                        done as f32 / total as f32
                    } else {
                        0.0
                    });
                }
                Ok(junk::JunkEvent::CleanDone(rep)) => {
                    self.junk_busy = None;
                    self.junk_progress = None;
                    let freed_something = rep.bytes > 0 || rep.removed_files > 0;
                    let msg = if rep.failed > 0 && !freed_something {
                        format!(
                            "清理失败：{} 个文件无法删除（可能正被其他程序占用）",
                            rep.failed
                        )
                    } else {
                        let mut m = format!(
                            "已清理 {} 个文件，释放 {}",
                            rep.removed_files,
                            fmt_bytes(rep.bytes)
                        );
                        if rep.failed > 0 {
                            m.push_str(&format!(
                                "；另有 {} 个文件正被占用或无法删除，已跳过",
                                rep.failed
                            ));
                        }
                        m
                    };
                    let ok = rep.failed == 0 || freed_something;
                    self.junk_notice = Some((msg, ok));
                    keep = false;
                    self.start_junk_scan();
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.junk_busy = None;
                    self.junk_progress = None;
                    self.junk_scanned = true;
                    keep = false;
                    break;
                }
            }
        }
        if keep {
            self.junk_rx = Some(rx);
        }
        if self.junk_rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn render_junk_page(&mut self, ui: &mut Ui) {
        let p = self.palette;
        if !self.junk_scanned && self.junk_rx.is_none() && self.junk_busy.is_none() {
            self.start_junk_scan();
        }
        let busy = self.junk_rx.is_some() || self.junk_busy.is_some();
        let cats = self.junk_cats.clone();
        let selected = self.junk_selected;
        let selected_bytes: u64 = cats
            .iter()
            .filter(|c| selected[c.kind.index()])
            .map(|c| c.bytes)
            .sum();
        let total_files: usize = cats.iter().map(|c| c.files).sum();
        let found_count = cats.iter().filter(|c| c.bytes > 0 || c.files > 0).count();
        let sel_count = selected.iter().filter(|&&b| b).count();
        let scanning = self.junk_busy.is_some() && !self.junk_scanned;
        let count_text = if scanning {
            "正在扫描…".to_string()
        } else {
            format!("已选 {} 项 · 可释放 {}", sel_count, fmt_bytes(selected_bytes))
        };
        self.render_header(
            ui,
            "清理系统垃圾",
            "扫描系统临时文件、浏览器缓存、更新缓存与错误报告 · 一键安全释放磁盘空间",
            &count_text,
        );
        ui.add_space(14.0);

        if let Some(busy_text) = self.junk_busy.clone() {
            Frame::new()
                .fill(p.accent_soft)
                .stroke(Stroke::new(1.0, p.accent))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin {
                    left: 12,
                    right: 12,
                    top: 9,
                    bottom: 9,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                        ui.add(
                            egui::Label::new(
                                RichText::new(busy_text).font(reg(12.0)).color(p.text),
                            )
                            .wrap(),
                        );
                    });
                    if let Some(prog) = self.junk_progress {
                        ui.add_space(6.0);
                        let (bar, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 6.0),
                            Sense::hover(),
                        );
                        let painter = ui.painter();
                        painter.rect_filled(bar, CornerRadius::same(3), p.track);
                        let w = bar.width() * prog.clamp(0.0, 1.0);
                        if w > 1.0 {
                            painter.rect_filled(
                                Rect::from_min_size(bar.min, Vec2::new(w, bar.height())),
                                CornerRadius::same(3),
                                p.accent,
                            );
                        }
                    }
                });
            ui.add_space(10.0);
        }
        if let Some((msg, ok)) = self.junk_notice.clone() {
            let (fill, stroke, fg) = if ok {
                (p.surface_alt, p.success, p.text)
            } else {
                (p.warn_soft, p.danger, p.danger)
            };
            Frame::new()
                .fill(fill)
                .stroke(Stroke::new(1.0, stroke))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin {
                    left: 12,
                    right: 12,
                    top: 9,
                    bottom: 9,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(egui::Label::new(RichText::new(msg).font(reg(12.0)).color(fg)).wrap());
                });
            ui.add_space(10.0);
        }

        let mut do_rescan = false;
        let mut do_clean = false;
        let summary_sub = if scanning {
            "正在扫描，结果实时更新…".to_string()
        } else if found_count == 0 {
            "未发现可清理的垃圾".to_string()
        } else {
            format!("共发现 {} 项垃圾 · 约 {} 个文件", found_count, total_files)
        };
        let summary_hint = if busy {
            "扫描或清理进行中…"
        } else if selected_bytes == 0 {
            "请先勾选包含垃圾的清理项目"
        } else {
            "将清理所选项目，正在使用的文件会自动跳过"
        };
        settings_card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("可释放空间")
                            .font(reg(11.5))
                            .color(p.text_secondary),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(fmt_bytes(selected_bytes))
                            .font(bold(26.0))
                            .color(if selected_bytes > 0 { p.accent } else { p.text_muted }),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(&summary_sub)
                            .font(reg(11.5))
                            .color(p.text_muted),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let clean_enabled = !busy && selected_bytes > 0;
                    if solid_button_enabled(ui, "立即清理", p.accent, &p, clean_enabled).clicked() {
                        do_clean = true;
                    }
                    ui.add_space(8.0);
                    if flat_button(ui, "重新扫描", None, &p).clicked() && !busy {
                        do_rescan = true;
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new(summary_hint).font(reg(11.0)).color(p.text_muted));
                });
            });
        });
        ui.add_space(12.0);

        let mut sel = selected;
        let mut toggle_all = false;
        settings_card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("清理项目").font(bold(13.5)).color(p.text));
                ui.add_space(4.0);
                ui.label(
                    RichText::new("勾选需要清理的内容")
                        .font(reg(11.5))
                        .color(p.text_muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let all_on = sel.iter().all(|&b| b);
                    if flat_button(ui, if all_on { "取消全选" } else { "全选" }, None, &p).clicked() {
                        toggle_all = true;
                    }
                });
            });
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    RichText::new("清理会永久删除所选临时文件、缓存与日志；正在被程序占用的文件会自动跳过。浏览器书签、密码、Cookie 与登录状态不会受影响。")
                        .font(reg(11.5))
                        .color(p.text_muted),
                )
                .wrap(),
            );
            ui.add_space(10.0);
            for kind in junk::ALL_KINDS {
                let cat = cats.iter().find(|c| c.kind == kind);
                let is_sel = sel[kind.index()];
                let mut tip = String::new();
                if let Some(c) = cat {
                    if !c.locations.is_empty() {
                        let mut lines: Vec<String> =
                            c.locations.iter().take(12).cloned().collect();
                        if c.locations.len() > 12 {
                            lines.push(format!("… 共 {} 处", c.locations.len()));
                        }
                        tip = format!("扫描位置：\n{}", lines.join("\n"));
                    }
                }
                let resp = Frame::new()
                    .fill(p.surface_alt)
                    .stroke(Stroke::new(1.0, p.border_soft))
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(Margin {
                        left: 12,
                        right: 12,
                        top: 10,
                        bottom: 10,
                    })
                    .show(ui, |ui| {
                        let row_w = ui.available_width();
                        ui.set_width(row_w);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
                            if check_box(ui, is_sel, &p).clicked() {
                                sel[kind.index()] = !is_sel;
                            }
                            let right_w = 160.0;
                            let left_w = (row_w - right_w - 24.0 - 28.0).max(180.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(left_w, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_width(left_w);
                                    ui.label(
                                        RichText::new(kind.name())
                                            .font(bold(13.0))
                                            .color(p.text),
                                    );
                                    ui.add_space(2.0);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(kind.desc())
                                                .font(reg(11.5))
                                                .color(p.text_secondary),
                                        )
                                        .wrap(),
                                    );
                                },
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(right_w);
                                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                        match cat {
                                            Some(c) => {
                                                ui.label(
                                                    RichText::new(fmt_bytes(c.bytes))
                                                        .font(bold(13.5))
                                                        .color(if c.bytes > 0 {
                                                            p.accent
                                                        } else {
                                                            p.text_muted
                                                        }),
                                                );
                                            }
                                            None => {
                                                ui.add(
                                                    egui::Spinner::new()
                                                        .size(12.0)
                                                        .color(p.text_muted),
                                                );
                                                ui.label(
                                                    RichText::new("扫描中…")
                                                        .font(reg(11.0))
                                                        .color(p.text_muted),
                                                );
                                            }
                                        }
                                    });
                                    ui.add_space(2.0);
                                    if let Some(c) = cat {
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Min),
                                            |ui| {
                                                let unit = if c.kind
                                                    == junk::JunkKind::RecycleBin
                                                {
                                                    "个项目"
                                                } else {
                                                    "个文件"
                                                };
                                                ui.label(
                                                    RichText::new(format!(
                                                        "{} {}",
                                                        c.files, unit
                                                    ))
                                                    .font(reg(11.0))
                                                    .color(p.text_muted),
                                                );
                                            },
                                        );
                                    }
                                });
                            });
                        });
                    })
                    .response;
                if !tip.is_empty() {
                    resp.on_hover_text(tip);
                }
                ui.add_space(6.0);
            }
        });

        self.junk_selected = sel;
        if toggle_all {
            let all_on = self.junk_selected.iter().all(|&b| b);
            self.junk_selected = [!all_on; 5];
        }
        if do_rescan && self.junk_rx.is_none() && self.junk_busy.is_none() {
            self.junk_notice = None;
            self.start_junk_scan();
        }
        if do_clean && !busy && selected_bytes > 0 {
            self.junk_confirm = true;
        }
    }

    fn render_junk_modal(&mut self, ctx: &egui::Context) {
        if !self.junk_confirm {
            return;
        }
        let p = self.palette;
        let chosen: Vec<junk::JunkCategory> = self
            .junk_cats
            .iter()
            .filter(|c| self.junk_selected[c.kind.index()])
            .filter(|c| c.bytes > 0 || c.files > 0)
            .cloned()
            .collect();
        if chosen.is_empty() {
            self.junk_confirm = false;
            return;
        }
        let total_bytes: u64 = chosen.iter().map(|c| c.bytes).sum();
        let total_files: usize = chosen.iter().map(|c| c.files).sum();
        let names: Vec<String> = chosen
            .iter()
            .map(|c| c.kind.name().to_string())
            .collect();
        let mut open = true;
        let mut cancel = false;
        let mut confirmed = false;
        let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        egui::Window::new("确认清理系统垃圾")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(540.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("确定要清理所选的系统垃圾吗？")
                        .font(bold(15.0))
                        .color(p.text),
                );
                ui.add_space(8.0);
                let rows = vec![
                    ("清理项目", names.join("、")),
                    ("预计释放", fmt_bytes(total_bytes)),
                    ("文件数量", format!("约 {} 个", total_files)),
                ];
                info_rows(ui, &p, &rows);
                ui.add_space(10.0);
                ui.add(
                    egui::Label::new(
                        RichText::new("所选临时文件、缓存、日志与回收站内容将被永久删除，无法恢复；正在被程序占用的文件会自动跳过。")
                            .font(reg(12.0))
                            .color(p.warn),
                    )
                    .wrap(),
                );
                ui.add_space(14.0);
                ui.separator();
                ui.add_space(6.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if solid_button_enabled(ui, "确认清理", p.accent, &p, true).clicked() {
                        confirmed = true;
                    }
                    ui.add_space(8.0);
                    if flat_button(ui, "取消", None, &p).clicked() {
                        cancel = true;
                    }
                });
            });
        if !open || cancel || esc {
            self.junk_confirm = false;
            return;
        }
        if confirmed {
            self.junk_confirm = false;
            let (tx, rx) = std::sync::mpsc::channel();
            self.junk_rx = Some(rx);
            self.junk_busy = Some("正在清理系统垃圾…".to_string());
            self.junk_progress = Some(0.0);
            self.junk_notice = None;
            junk::clean(chosen, tx);
        }
    }

    // ======================= Settings page =======================

    fn render_settings(&mut self, ui: &mut Ui) {
        let p = self.palette;
        self.render_header(ui, "设置", "壁纸、外观、采样周期、更新与运行信息", APP_VERSION_TAG);
        ui.add_space(14.0);

        let mut new_theme: Option<bool> = None;
        let mut new_refresh: Option<u32> = None;
        let mut new_wallpaper: Option<String> = None;
        let mut new_opacity: Option<f64> = None;
        let mut new_min_tray: Option<bool> = None;
        let mut new_auto_start: Option<bool> = None;
        let mut new_dev_mode: Option<bool> = None;
        let mut pick_custom = false;
        let mut open_dir = false;

        // Wallpaper + frosted glass
        settings_card(ui, &p, |ui| {
            ui.label(RichText::new("壁纸与毛玻璃").font(bold(13.5)).color(p.text));
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new("为窗口选择背景壁纸，界面面板会以半透明毛玻璃效果透出壁纸。")
                        .font(reg(11.5))
                        .color(p.text_secondary),
                )
                .wrap(),
            );
            ui.add_space(10.0);

            let current = self.cfg.Wallpaper.clone();
            let avail = ui.available_width();
            let gap = 10.0;
            let target = 172.0;
            let cols = (((avail + gap) / (target + gap)).floor() as usize).clamp(2, 7);
            let w = ((avail - gap * (cols - 1) as f32) / cols as f32).floor();
            let h = ((w - 6.0) * 0.625 + 27.0).floor();
            let mut tiles: Vec<(&str, &str)> = vec![("none", "无壁纸")];
            for (id, name) in wallpaper::BUILTINS.iter().copied() {
                tiles.push((id, name));
            }
            tiles.push(("custom", "自定义"));
            for chunk in tiles.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
                    for (id, label) in chunk {
                        let tex = if *id == "custom" {
                            self.wall_thumbs.get("custom")
                        } else {
                            self.wall_thumbs.get(*id)
                        };
                        let selected = current.as_str() == *id;
                        if paint_wall_tile(ui, tex, label, selected, w, h, &p, *id != "none") {
                            new_wallpaper = Some((*id).to_string());
                        }
                    }
                });
                ui.add_space(gap);
            }

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
                if flat_button(ui, "选择本地图片…", Some(IconKind::Folder), &p).clicked() {
                    pick_custom = true;
                }
                let txt = if self.cfg.WallpaperPath.trim().is_empty() {
                    "未选择本地图片（支持 PNG / JPG / BMP）".to_string()
                } else {
                    format!("当前图片：{}", self.cfg.WallpaperPath)
                };
                ui.add(
                    egui::Label::new(RichText::new(txt).font(reg(11.5)).color(p.text_muted)).wrap(),
                );
            });
            if let Some(err) = &self.wall_error {
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("壁纸加载失败：{}", err))
                            .font(reg(11.5))
                            .color(p.danger),
                    )
                    .wrap(),
                );
            }
            ui.add_space(12.0);

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(12.0, 0.0);
                fixed_cell(ui, 120.0, 26.0, |ui| {
                    ui.label(RichText::new("毛玻璃不透明度").font(reg(12.5)).color(p.text));
                });
                let mut val = self.cfg.GlassOpacity.clamp(40.0, 100.0);
                ui.spacing_mut().slider_width = 280.0;
                let enabled = current != "none";
                let resp = ui.add_enabled(
                    enabled,
                    egui::Slider::new(&mut val, 40.0..=100.0).show_value(false),
                );
                if resp.changed() {
                    new_opacity = Some(val);
                }
                fixed_cell(ui, 48.0, 26.0, |ui| {
                    ui.label(
                        RichText::new(format!("{}%", val.round() as i32))
                            .font(bold(12.5))
                            .color(if enabled { p.text } else { p.text_muted }),
                    );
                });
            });
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new("数值越低，面板越通透、壁纸透出越多；100% 时为完全不透明。")
                        .font(reg(11.5))
                        .color(p.text_muted),
                )
                .wrap(),
            );
        });
        ui.add_space(12.0);

        // Appearance + Refresh interval
        two_col_cards(
            ui,
            &p,
            |ui| {
                ui.label(RichText::new("外观与启动").font(bold(13.5)).color(p.text));
                ui.add_space(4.0);
                ui.label(
                    RichText::new("切换深色 / 浅色主题与启动行为，立即生效并保存。")
                        .font(reg(11.5))
                        .color(p.text_secondary),
                );
                ui.add_space(10.0);
                let selected = if self.dark { 0 } else { 1 };
                if let Some(idx) = segmented(ui, "theme_seg", &["深色", "浅色"], selected, &p) {
                    new_theme = Some(idx == 0);
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
                    fixed_cell(ui, 64.0, 31.0, |ui| {
                        ui.label(RichText::new("关闭按钮").font(reg(12.5)).color(p.text));
                    });
                    let selected = if self.cfg.MinimizeToTray { 1 } else { 0 };
                    if let Some(idx) = segmented(
                        ui,
                        "close_action_seg",
                        &["退出程序", "最小化到托盘"],
                        selected,
                        &p,
                    ) {
                        new_min_tray = Some(idx == 1);
                    }
                });
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        RichText::new("最小化到托盘后程序在后台继续监控，点击右下角托盘图标恢复窗口，右键可退出。")
                            .font(reg(11.5))
                            .color(p.text_muted),
                    )
                    .wrap(),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
                    fixed_cell(ui, 64.0, 31.0, |ui| {
                        ui.label(RichText::new("开机自启").font(reg(12.5)).color(p.text));
                    });
                    let selected = if self.auto_start { 1 } else { 0 };
                    if let Some(idx) =
                        segmented(ui, "autostart_seg", &["关闭", "开启"], selected, &p)
                    {
                        new_auto_start = Some(idx == 1);
                    }
                });
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        RichText::new("开启后登录 Windows 会延迟 3 秒自动启动本程序，并以管理员权限运行，无需手动确认。")
                            .font(reg(11.5))
                            .color(p.text_muted),
                    )
                    .wrap(),
                );
                if let Some(err) = &self.auto_start_error {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(err).font(reg(11.5)).color(p.danger),
                        )
                        .wrap(),
                    );
                }
            },
            |ui| {
                ui.label(RichText::new("刷新间隔").font(bold(13.5)).color(p.text));
                ui.add_space(4.0);
                ui.label(
                    RichText::new("硬件传感器的采样与风扇输出更新周期。")
                        .font(reg(11.5))
                        .color(p.text_secondary),
                );
                ui.add_space(10.0);
                let options: [(u32, &str); 4] = [(500, "0.5 秒"), (1000, "1 秒"), (2000, "2 秒"), (3000, "3 秒")];
                let current = self.cfg.RefreshMs;
                let label = options
                    .iter()
                    .find(|(ms, _)| *ms == current)
                    .map(|(_, l)| (*l).to_string())
                    .unwrap_or_else(|| format!("{} 毫秒", current));
                egui::ComboBox::from_id_salt("refresh_combo")
                    .selected_text(RichText::new(label).font(reg(12.5)).color(p.text))
                    .width(180.0)
                    .show_ui(ui, |ui| {
                        for (ms, l) in options {
                            if ui
                                .selectable_label(current == ms, RichText::new(l).font(reg(12.5)))
                                .clicked()
                            {
                                new_refresh = Some(ms);
                            }
                        }
                    });
            },
        );
        ui.add_space(12.0);

        let mut check_update = false;
        let mut run_update = false;
        let mut source_changed = false;
        let mut source_reset = false;
        settings_card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("软件更新").font(bold(13.5)).color(p.text));
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!("当前版本 v{}", APP_VERSION))
                        .font(reg(11.5))
                        .color(p.text_muted),
                );
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new("更新源路径（留空使用默认路径，支持本地目录或 UNC 共享路径）")
                    .font(reg(11.5))
                    .color(p.text_secondary),
            );
            ui.add_space(4.0);
            let field_w = (ui.available_width() - 4.0).clamp(240.0, 560.0);
            let edit = Frame::new()
                .fill(p.surface_alt)
                .stroke(Stroke::new(1.0, p.border_soft))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin {
                    left: 10,
                    right: 10,
                    top: 5,
                    bottom: 5,
                })
                .show(ui, |ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.cfg.UpdateSource)
                            .frame(false)
                            .font(reg(12.0))
                            .text_color(p.text)
                            .hint_text(
                                RichText::new(update::UPDATE_SOURCE)
                                    .font(reg(12.0))
                                    .color(p.text_muted),
                            )
                            .desired_width(field_w),
                    )
                });
            if edit.inner.changed() {
                source_changed = true;
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "当前生效：{}",
                        update::effective_source(&self.cfg.UpdateSource)
                    ))
                    .font(reg(11.5))
                    .color(p.text_secondary),
                );
                if !self.cfg.UpdateSource.trim().is_empty()
                    && flat_button(ui, "恢复默认", None, &p).clicked()
                {
                    source_reset = true;
                }
            });
            if let Some(info) = self.update_info.clone() {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!(
                        "发现新版本 v{}（{:.1} MB）",
                        info.version,
                        info.size as f64 / (1024.0 * 1024.0)
                    ))
                    .font(bold(12.5))
                    .color(p.accent),
                );
                if !info.notes.is_empty() {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&info.notes)
                                .font(reg(11.5))
                                .color(p.text_secondary),
                        )
                        .wrap(),
                    );
                }
            }
            if let Some(busy) = self.update_busy.clone() {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                    ui.label(
                        RichText::new(busy)
                            .font(reg(11.5))
                            .color(p.text_secondary),
                    );
                });
            }
            if let Some((msg, ok)) = self.update_notice.clone() {
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(msg)
                            .font(reg(11.5))
                            .color(if ok { p.success } else { p.danger }),
                    )
                    .wrap(),
                );
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
                let busy = self.update_rx.is_some();
                if solid_button_enabled(ui, "检查更新", p.accent, &p, !busy).clicked() {
                    check_update = true;
                }
                if self.update_info.is_some()
                    && solid_button_enabled(ui, "立即更新", p.accent, &p, !busy).clicked()
                {
                    run_update = true;
                }
            });
        });
        ui.add_space(12.0);
        if source_reset {
            self.cfg.UpdateSource.clear();
            source_changed = true;
        }
        if source_changed {
            self.update_info = None;
            self.update_notice = None;
            self.mark_dirty();
        }
        if check_update {
            self.start_update_check();
        }
        if run_update {
            self.start_update_prepare();
        }

        settings_card(ui, &p, |ui| {
            ui.label(RichText::new("开发者模式").font(bold(13.5)).color(p.text));
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new("开启后侧边栏会显示“开发者”页面，可查看运行状态、原始配置与快照，并导出诊断信息。也可使用 --dev 参数临时开启。")
                        .font(reg(11.5))
                        .color(p.text_secondary),
                )
                .wrap(),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(12.0, 0.0);
                fixed_cell(ui, 120.0, 26.0, |ui| {
                    ui.label(RichText::new("开发者模式").font(reg(12.5)).color(p.text));
                });
                let selected = if self.cfg.DeveloperMode { 1 } else { 0 };
                if let Some(idx) = segmented(ui, "dev_mode_seg", &["关闭", "开启"], selected, &p) {
                    new_dev_mode = Some(idx == 1);
                }
            });
        });
        ui.add_space(12.0);
        if let Some(enabled) = new_dev_mode {
            if enabled != self.cfg.DeveloperMode {
                self.cfg.DeveloperMode = enabled;
                if !enabled && self.page == Page::Developer {
                    self.page = Page::Settings;
                }
                self.dev_notice = None;
                self.mark_dirty();
            }
        }

        // Hardware & driver + About
        let elevated = self.is_elevated();
        let controls = self.snapshot.as_ref().map(|s| s.controls.len()).unwrap_or(0);
        let valid_temps = self.valid_temp_count();
        let hw_access = self.hardware_access_text();
        two_col_cards(
            ui,
            &p,
            |ui| {
                ui.label(RichText::new("硬件与驱动").font(bold(13.5)).color(p.text));
                ui.add_space(10.0);
                let rows = [
                    ("运行权限", if elevated { "管理员（已提权）".to_string() } else { "普通用户（无提权）".to_string() }),
                    ("硬件访问", hw_access.clone()),
                    ("可控风扇通道", format!("{} 路", controls)),
                    ("温度传感器", format!("{} 个", valid_temps)),
                ];
                info_rows(ui, &p, &rows);
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        RichText::new("退出时自动将全部受控风扇恢复为默认（BIOS）策略。")
                            .font(reg(11.5))
                            .color(p.text_muted),
                    )
                    .wrap(),
                );
            },
            |ui| {
                ui.label(RichText::new("关于").font(bold(13.5)).color(p.text));
                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            format!(
                                "飞火流星 {} — 风扇温度监控与控制工具，纯 Rust 实现（egui + 内置 WinRing0 驱动）。",
                                APP_VERSION
                            ),
                        )
                        .font(reg(12.0))
                        .color(p.text_secondary),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                let path = config::config_path();
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("配置文件：{}", path.to_string_lossy()))
                            .font(reg(11.5))
                            .color(p.text_muted),
                    )
                    .wrap(),
                );
                ui.add_space(10.0);
                if flat_button(ui, "打开配置目录", None, &p).clicked() {
                    open_dir = true;
                }
            },
        );

        if let Some(w) = new_wallpaper {
            if w == "custom" && self.cfg.WallpaperPath.trim().is_empty() {
                pick_custom = true;
            } else if self.cfg.Wallpaper != w {
                self.cfg.Wallpaper = w;
                self.mark_dirty();
            }
        }
        if pick_custom {
            if let Some(path) = wallpaper::pick_image() {
                self.cfg.WallpaperPath = path;
                self.cfg.Wallpaper = "custom".to_string();
                self.wall_key.clear();
                self.mark_dirty();
            }
        }
        if let Some(v) = new_opacity {
            if (self.cfg.GlassOpacity - v).abs() > 0.01 {
                self.cfg.GlassOpacity = v.clamp(40.0, 100.0);
                self.mark_dirty();
            }
        }
        if let Some(dark) = new_theme {
            self.set_theme(ui.ctx(), dark);
        }
        if let Some(v) = new_min_tray {
            if self.cfg.MinimizeToTray != v {
                self.cfg.MinimizeToTray = v;
                if let Some(t) = &mut self.tray {
                    t.set_icon(v);
                }
                self.mark_dirty();
            }
        }
        if let Some(v) = new_auto_start {
            if v != self.auto_start {
                match win::set_auto_start(v) {
                    Ok(()) => {
                        self.auto_start = v;
                        self.auto_start_error = None;
                    }
                    Err(e) => {
                        self.auto_start_error = Some(e);
                    }
                }
            }
        }
        if let Some(ms) = new_refresh {
            if ms != self.cfg.RefreshMs {
                self.cfg.RefreshMs = ms;
                self.hw.set_interval(ms);
                self.mark_dirty();
            }
        }
        if open_dir {
            win::open_config_dir(&config::config_dir().to_string_lossy());
        }
    }

    // ======================= Developer page =======================

    fn write_diagnostics(&self) -> Result<std::path::PathBuf, String> {
        use std::fmt::Write as _;
        let mut out = String::new();
        let _ = writeln!(out, "飞火流星 v{} 诊断信息", APP_VERSION);
        let _ = writeln!(out, "PID: {}", std::process::id());
        let _ = writeln!(
            out,
            "程序路径: {}",
            std::env::current_exe()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| "未知".to_string())
        );
        let _ = writeln!(out, "配置文件: {}", config::config_path().display());
        let _ = writeln!(out, "更新源: {}", self.update_source());
        let _ = writeln!(out, "\n== InitStatus ==\n{:#?}", self.init);
        let _ = writeln!(
            out,
            "\n== Config ==\n{}",
            serde_json::to_string_pretty(&self.cfg).unwrap_or_default()
        );
        if let Some(s) = &self.snapshot {
            let _ = writeln!(out, "\n== Snapshot ==\n{:#?}", s);
        }
        if let Some(info) = &self.update_info {
            let _ = writeln!(
                out,
                "\n== Update ==\nversion={} size={} installer={}",
                info.version,
                info.size,
                info.installer.display()
            );
        }
        let path = config::config_dir().join("diagnostics.txt");
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&path, out).map_err(|e| format!("写入诊断文件失败：{}", e))?;
        Ok(path)
    }

    fn render_developer(&mut self, ui: &mut Ui) {
        let p = self.palette;
        self.render_header(ui, "开发者", "运行状态、原始配置与诊断导出", APP_VERSION_TAG);
        ui.add_space(14.0);

        let mut open_cfg_dir = false;
        let mut export_diag = false;
        let mut copy_cfg = false;
        let mut exit_dev = false;

        let cfg_json = serde_json::to_string_pretty(&self.cfg).unwrap_or_default();
        let snapshot = self.snapshot.clone();
        let init = self.init.clone();
        let exe_path = std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| "未知".to_string());
        let config_path = config::config_path().to_string_lossy().to_string();
        let update_source_text = self.update_source();

        settings_card(ui, &p, |ui| {
            ui.label(RichText::new("运行状态").font(bold(13.5)).color(p.text));
            ui.add_space(8.0);
            let rows = [
                ("版本", format!("v{}", APP_VERSION)),
                ("进程 PID", std::process::id().to_string()),
                ("程序路径", exe_path.clone()),
                ("配置文件", config_path.clone()),
                ("采样周期", format!("{} ms", self.cfg.RefreshMs)),
                ("更新源", update_source_text.clone()),
                (
                    "管理员权限",
                    if self.is_elevated() { "是" } else { "否" }.to_string(),
                ),
                ("硬件访问", self.hardware_access_text()),
            ];
            info_rows(ui, &p, &rows);
            ui.add_space(8.0);
            if let Some(i) = &init {
                ui.label(
                    RichText::new(format!(
                        "硬件初始化：elevated={}  nct_found={}  driver_error={}",
                        i.elevated,
                        i.nct_found,
                        i.driver_error
                            .clone()
                            .unwrap_or_else(|| "无".to_string())
                    ))
                    .font(FontId::monospace(11.0))
                    .color(p.text_secondary),
                );
            } else {
                ui.label(
                    RichText::new("硬件初始化：等待硬件线程返回…")
                        .font(reg(11.5))
                        .color(p.text_muted),
                );
            }
        });
        ui.add_space(12.0);

        settings_card(ui, &p, |ui| {
            ui.label(RichText::new("采样与控制概览").font(bold(13.5)).color(p.text));
            ui.add_space(8.0);
            if let Some(s) = &snapshot {
                let valid_temps = s.temps.iter().filter(|r| r.value.is_some()).count();
                let valid_fans = s.fans.iter().filter(|r| r.value.is_some()).count();
                let rows = [
                    (
                        "温度传感器",
                        format!("{} 个（有效 {} 个）", s.temps.len(), valid_temps),
                    ),
                    (
                        "转速传感器",
                        format!("{} 个（有效 {} 个）", s.fans.len(), valid_fans),
                    ),
                    ("风扇控制通道", format!("{} 路", s.controls.len())),
                    ("硬件设备", format!("{} 个", s.devices.len())),
                    ("采样耗时", format!("{:.2} ms", s.update_ms)),
                    ("最近采样", s.timestamp.clone()),
                    (
                        "采样错误",
                        s.error.clone().unwrap_or_else(|| "无".to_string()),
                    ),
                ];
                info_rows(ui, &p, &rows);
                ui.add_space(10.0);
                ui.label(
                    RichText::new("控制通道原始读数").font(bold(12.5)).color(p.text),
                );
                ui.add_space(4.0);
                if s.controls.is_empty() {
                    ui.label(
                        RichText::new("暂无风扇控制通道")
                            .font(reg(11.5))
                            .color(p.text_muted),
                    );
                } else {
                    for c in &s.controls {
                        let out = c
                            .output_percent
                            .map(|v| format!("{:.1}%", v))
                            .unwrap_or_else(|| "-".to_string());
                        let rpm = c
                            .paired_rpm
                            .map(|v| format!("{:.0} RPM", v))
                            .unwrap_or_else(|| "-".to_string());
                        ui.label(
                            RichText::new(format!(
                                "{} [{}]  输出={}  配对转速={}  警告={}",
                                c.name,
                                c.id,
                                out,
                                rpm,
                                c.warning.clone().unwrap_or_else(|| "无".to_string())
                            ))
                            .font(FontId::monospace(11.0))
                            .color(p.text_secondary),
                        );
                    }
                }
            } else {
                ui.label(
                    RichText::new("暂无硬件快照")
                        .font(reg(11.5))
                        .color(p.text_muted),
                );
            }
        });
        ui.add_space(12.0);

        settings_card(ui, &p, |ui| {
            ui.label(RichText::new("原始数据").font(bold(13.5)).color(p.text));
            ui.add_space(6.0);
            let snap_text = snapshot
                .as_ref()
                .map(|s| format!("{:#?}", s))
                .unwrap_or_else(|| "暂无快照".to_string());
            egui::CollapsingHeader::new("硬件快照（Debug）")
                .id_salt("dev_snapshot")
                .default_open(false)
                .show(ui, |ui| {
                    ScrollArea::vertical()
                        .max_height(260.0)
                        .id_salt("dev_snapshot_scroll")
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&snap_text)
                                        .font(FontId::monospace(11.0))
                                        .color(p.text_secondary),
                                )
                                .wrap(),
                            );
                        });
                });
            egui::CollapsingHeader::new("当前配置（JSON）")
                .id_salt("dev_config")
                .default_open(false)
                .show(ui, |ui| {
                    ScrollArea::vertical()
                        .max_height(260.0)
                        .id_salt("dev_config_scroll")
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&cfg_json)
                                        .font(FontId::monospace(11.0))
                                        .color(p.text_secondary),
                                )
                                .wrap(),
                            );
                        });
                });
            ui.add_space(8.0);
            if let Some((msg, ok)) = &self.dev_notice {
                ui.add(
                    egui::Label::new(
                        RichText::new(msg)
                            .font(reg(11.5))
                            .color(if *ok { p.success } else { p.danger }),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
                if flat_button(ui, "导出诊断信息", None, &p).clicked() {
                    export_diag = true;
                }
                if flat_button(ui, "复制配置 JSON", None, &p).clicked() {
                    copy_cfg = true;
                }
                if flat_button(ui, "打开配置目录", None, &p).clicked() {
                    open_cfg_dir = true;
                }
                if flat_button(ui, "退出开发者模式", None, &p).clicked() {
                    exit_dev = true;
                }
            });
        });

        if export_diag {
            self.dev_notice = Some(match self.write_diagnostics() {
                Ok(path) => (format!("已导出诊断信息：{}", path.display()), true),
                Err(e) => (e, false),
            });
        }
        if copy_cfg {
            ui.ctx().copy_text(cfg_json);
            self.dev_notice = Some(("已复制当前配置 JSON".to_string(), true));
        }
        if open_cfg_dir {
            win::open_config_dir(&config::config_dir().to_string_lossy());
        }
        if exit_dev {
            self.cfg.DeveloperMode = false;
            self.page = Page::Settings;
            self.dev_notice = None;
            self.mark_dirty();
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        #[cfg(windows)]
        if let Some(t) = &mut self.tray {
            if let Ok(wh) = frame.window_handle() {
                if let RawWindowHandle::Win32(w) = wh.as_raw() {
                    t.set_main_window(w.hwnd.get() as isize);
                }
            }
        }
        #[cfg(not(windows))]
        let _ = &frame;
        let tray_events = self.tray.as_ref().map(|t| t.poll()).unwrap_or_default();
        for ev in tray_events {
            match ev {
                TrayEvent::Show => self.show_from_tray(ctx),
                TrayEvent::Quit => self.quit_app(ctx),
            }
        }
        if let Some(t) = &self.tray {
            if t.quit_requested() && !self.force_quit {
                self.quit_app(ctx);
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.force_quit && self.tray_can_hide() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.hide_to_tray(ctx);
        }
        if let Ok(init) = self.hw.init_rx.try_recv() {
            self.init = Some(init);
        }
        if let Ok(cpuz) = self.hw.cpuz_rx.try_recv() {
            self.cpuz = Some(cpuz);
        }
        while let Ok(gpuz) = self.hw.gpuz_rx.try_recv() {
            self.gpuz = Some(gpuz);
        }
        while let Ok(disks) = self.hw.disk_rx.try_recv() {
            self.disks = Some(disks);
        }
        while let Ok(snap) = self.hw.snap_rx.try_recv() {
            self.apply_snapshot(snap);
        }
        if self.dirty {
            if let Some(t) = self.last_change {
                if t.elapsed() >= Duration::from_millis(600) {
                    let _ = config::save(&self.cfg);
                    self.dirty = false;
                }
            }
        }

        self.sync_wallpaper(ctx);
        self.rebuild_palette(ctx);
        self.draw_wallpaper(ctx);
        self.poll_sw_tasks();
        self.poll_installed_scan();
        self.poll_update(ctx);
        self.poll_store_tasks(ctx);
        self.poll_store_update_check(ctx);
        self.poll_junk_tasks(ctx);
        self.poll_bench();
        self.track_bench_peaks();

        let ctx2 = ctx.clone();
        self.render_titlebar(&ctx2);
        self.render_sidebar(&ctx2);

        let p = self.palette;
        egui::CentralPanel::default()
            .frame(
                Frame::new().fill(p.bg).inner_margin(Margin {
                    left: 28,
                    right: 20,
                    top: 18,
                    bottom: 12,
                }),
            )
            .show(&ctx2, |ui| {
                ScrollArea::vertical()
                    .id_salt(match self.page {
                        Page::Monitor => "scroll_monitor",
                        Page::Fans => "scroll_fans",
                        Page::Hardware => "scroll_hw",
                        Page::Cpuz => "scroll_cpuz",
                        Page::Gpu => "scroll_gpu",
                        Page::Disk => "scroll_disk",
                        Page::Bench => "scroll_bench",
                        Page::Store => "scroll_store",
                        Page::Uninstall => "scroll_sw",
                        Page::Startup => "scroll_startup",
                        Page::Junk => "scroll_junk",
                        Page::Settings => "scroll_settings",
                        Page::Developer => "scroll_developer",
                    })
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        match self.page {
                            Page::Monitor => self.render_monitor(ui),
                            Page::Fans => self.render_fans_page(ui),
                            Page::Hardware => self.render_hardware(ui),
                            Page::Cpuz => self.render_cpuz(ui),
                            Page::Gpu => self.render_gpu(ui),
                            Page::Disk => self.render_disk(ui),
                            Page::Bench => self.render_bench_page(ui),
                            Page::Store => self.render_store_page(ui),
                            Page::Uninstall => self.render_uninstall_page(ui),
                            Page::Startup => self.render_startup_page(ui),
                            Page::Junk => self.render_junk_page(ui),
                            Page::Settings => self.render_settings(ui),
                            Page::Developer => self.render_developer(ui),
                        }
                        ui.add_space(12.0);
                    });
            });

        self.render_uninstall_modal(&ctx2);
        self.render_startup_modal(&ctx2);
        self.render_junk_modal(&ctx2);

        // Window resize handles for the borderless window.
        let screen = ctx.input(|i| i.screen_rect);
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if !maximized {
            if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
                let edge = 4.0;
                let in_buttons = pos.y <= 44.0 && pos.x >= screen.right() - 184.0;
                if !in_buttons {
                    let left = pos.x <= screen.left() + edge;
                    let right = pos.x >= screen.right() - edge;
                    let top = pos.y <= screen.top() + edge;
                    let bottom = pos.y >= screen.bottom() - edge;
                    if left || right || top || bottom {
                        let dir = match (left, right, top, bottom) {
                            (true, _, true, _) => Some(egui::ResizeDirection::NorthWest),
                            (_, true, true, _) => Some(egui::ResizeDirection::NorthEast),
                            (true, _, _, true) => Some(egui::ResizeDirection::SouthWest),
                            (_, true, _, true) => Some(egui::ResizeDirection::SouthEast),
                            (true, _, _, _) => Some(egui::ResizeDirection::West),
                            (_, true, _, _) => Some(egui::ResizeDirection::East),
                            (_, _, true, _) => Some(egui::ResizeDirection::North),
                            (_, _, _, true) => Some(egui::ResizeDirection::South),
                            _ => None,
                        };
                        if let Some(d) = dir {
                            ctx.set_cursor_icon(match d {
                                egui::ResizeDirection::NorthWest | egui::ResizeDirection::SouthEast => CursorIcon::ResizeNwSe,
                                egui::ResizeDirection::NorthEast | egui::ResizeDirection::SouthWest => CursorIcon::ResizeNeSw,
                                egui::ResizeDirection::East | egui::ResizeDirection::West => CursorIcon::ResizeHorizontal,
                                _ => CursorIcon::ResizeVertical,
                            });
                            if ctx.input(|i| i.pointer.primary_pressed()) {
                                ctx.send_viewport_cmd(ViewportCommand::BeginResize(d));
                            }
                        }
                    }
                }
            }
        }

        if self.dirty {
            if let Some(t) = self.last_change {
                let remain = Duration::from_millis(600).saturating_sub(t.elapsed());
                ctx.request_repaint_after(remain.max(Duration::from_millis(50)));
            }
        }
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let in_background = self.hidden_to_tray || minimized;
        let async_active = self.store_rx.is_some()
            || self.store_update_rx.is_some()
            || self.junk_rx.is_some()
            || self.sw_task_rx.is_some()
            || self.list_scan_rx.is_some()
            || self.update_rx.is_some();
        if self.bench_rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        } else if in_background {
            // 隐藏到托盘或最小化后不再按固定帧率重绘，仅在后台任务进行时唤醒轮询；
            // 托盘事件本身会通过 ctx.request_repaint() 主动唤醒界面。
            if async_active {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        } else if self.init.is_none() {
            ctx.request_repaint_after(Duration::from_millis(250));
        } else if async_active {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else {
            // 界面可见且无后台任务时，按硬件采样周期唤醒，避免空闲时持续 10 FPS 重绘。
            let wait = (self.cfg.RefreshMs.clamp(250, 10000) as u64).saturating_add(100);
            ctx.request_repaint_after(Duration::from_millis(wait));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.dirty {
            let _ = config::save(&self.cfg);
            self.dirty = false;
        }
        if let Some(mut t) = self.tray.take() {
            t.set_icon(false);
        }
        self.hw.shutdown();
    }
}

// ======================= Helpers =======================

fn pick_default_temp_source(snap: &Snapshot) -> String {
    let mut cpu: Vec<&Reading> = snap
        .temps
        .iter()
        .filter(|t| t.group == "CPU" && t.value.is_some())
        .collect();
    cpu.sort_by(|a, b| {
        (a.hardware_name.to_lowercase(), a.name.to_lowercase(), a.id.clone()).cmp(&(
            b.hardware_name.to_lowercase(),
            b.name.to_lowercase(),
            b.id.clone(),
        ))
    });
    if let Some(t) = cpu.iter().find(|t| t.name.to_lowercase().contains("tctl")) {
        return t.id.clone();
    }
    if let Some(t) = cpu.first() {
        return t.id.clone();
    }
    MAX_TEMP_ID.to_string()
}

fn resolve_temp_from(snap: Option<&Snapshot>, source_id: &str) -> (Option<f32>, String) {
    let Some(snap) = snap else {
        return (None, "最高温".to_string());
    };
    if source_id == MAX_TEMP_ID {
        let mut max: Option<(f32, String)> = None;
        for t in &snap.temps {
            if let Some(v) = t.value {
                if max.as_ref().map(|m| v > m.0).unwrap_or(true) {
                    max = Some((v, t.name.clone()));
                }
            }
        }
        match max {
            Some((v, name)) => (Some(v), name),
            None => (None, "最高温".to_string()),
        }
    } else {
        for t in &snap.temps {
            if t.id == source_id {
                return (t.value, t.name.clone());
            }
        }
        (None, "不可用".to_string())
    }
}

fn text_width(ui: &Ui, text: &str, font: FontId) -> f32 {
    ui.ctx()
        .fonts(|f| f.layout_no_wrap(text.to_string(), font, Color32::WHITE).size().x)
}

fn elide(ui: &Ui, text: &str, font: FontId, max_w: f32) -> String {
    if max_w <= 0.0 {
        return String::new();
    }
    if text_width(ui, text, font.clone()) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let candidate: String = chars[..mid].iter().collect::<String>() + "…";
        if text_width(ui, &candidate, font.clone()) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>() + "…"
}

fn empty_card(ui: &mut Ui, p: &Palette, text: &str) {
    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border_soft))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin { left: 16, right: 16, top: 14, bottom: 14 })
        .show(ui, |ui| {
            ui.set_width(520.0);
            ui.add(egui::Label::new(RichText::new(text).font(reg(12.0)).color(p.text_secondary)).wrap());
        });
}

fn paint_temp_card(ui: &mut Ui, rect: Rect, t: &Reading, p: &Palette) {
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(4), p.surface);
    painter.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, p.border_soft), StrokeKind::Inside);

    let text_color = if t.value.is_some() { p.text } else { p.text_muted };

    let left = rect.left() + 14.0;
    let right = rect.right() - 14.0;
    let group_w = text_width(ui, &t.group, bold(10.5));
    painter.text(Pos2::new(left, rect.top() + 12.0), Align2::LEFT_TOP, &t.group, bold(10.5), p.accent);
    let hw = elide(ui, &t.hardware_name, reg(10.5), right - left - group_w - 8.0);
    painter.text(Pos2::new(right, rect.top() + 12.5), Align2::RIGHT_TOP, hw, reg(10.5), p.text_muted);

    let name = elide(ui, &t.name, reg(12.0), right - left);
    painter.text(Pos2::new(left, rect.top() + 31.0), Align2::LEFT_TOP, name, reg(12.0), p.text_secondary);

    let value_str = match t.value {
        Some(v) => fmt_0_1(v),
        None => "—".to_string(),
    };
    let value_rect = painter.text(Pos2::new(left, rect.top() + 51.0), Align2::LEFT_TOP, &value_str, bold(26.0), text_color);
    if t.value.is_some() {
        painter.text(
            Pos2::new(value_rect.right() + 5.0, rect.top() + 51.0 + 35.0 - 17.0),
            Align2::LEFT_TOP,
            "°C",
            reg(12.0),
            p.text_secondary,
        );
    }
}

fn paint_speed_card(ui: &mut Ui, rect: Rect, f: &Reading, p: &Palette) {
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(4), p.surface);
    painter.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, p.border_soft), StrokeKind::Inside);

    let left = rect.left() + 14.0;
    let right = rect.right() - 14.0;
    let group_w = text_width(ui, &f.group, bold(10.5));
    painter.text(Pos2::new(left, rect.top() + 12.0), Align2::LEFT_TOP, &f.group, bold(10.5), p.accent);
    let hw = elide(ui, &f.hardware_name, reg(10.5), right - left - group_w - 8.0);
    painter.text(Pos2::new(right, rect.top() + 12.5), Align2::RIGHT_TOP, hw, reg(10.5), p.text_muted);

    let name = elide(ui, &f.name, reg(12.0), right - left);
    painter.text(Pos2::new(left, rect.top() + 31.0), Align2::LEFT_TOP, name, reg(12.0), p.text_secondary);

    let (value_str, color) = match f.value {
        Some(v) => (format!("{:.0}", v), p.text),
        None => ("—".to_string(), p.text_muted),
    };
    let value_rect = painter.text(Pos2::new(left, rect.top() + 51.0), Align2::LEFT_TOP, &value_str, bold(26.0), color);
    if f.value.is_some() {
        painter.text(
            Pos2::new(value_rect.right() + 6.0, rect.top() + 51.0 + 35.0 - 17.0),
            Align2::LEFT_TOP,
            "RPM",
            reg(12.0),
            p.text_secondary,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_fan_card(
    ui: &mut Ui,
    inner_w: f32,
    fan: &mut FanConfig,
    ctrl: Option<&ControlReading>,
    options: &[SourceOption],
    live_temp: Option<f32>,
    live_label: &str,
    state: &mut CurveState,
    manual_edits: &mut HashMap<String, String>,
    p: &Palette,
    changed: &mut bool,
) {
    let outer_w = inner_w + 34.0;
    ui.allocate_ui_with_layout(
        Vec2::new(outer_w, 0.0),
        Layout::top_down(Align::Min),
        |ui| {
            ui.set_width(outer_w);
    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border_soft))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin { left: 16, right: 16, top: 12, bottom: 16 })
        .show(ui, |ui| {
            ui.set_width(inner_w);

            // ---- Header: name + hardware info | mode segmented ----
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);
                let opt_widths = [seg_opt_width(ui, "默认"), seg_opt_width(ui, "手动"), seg_opt_width(ui, "曲线")];
                let seg_w = 4.0 + opt_widths[0] + opt_widths[1] + opt_widths[2];
                let name_w = inner_w - seg_w - 10.0;

                ui.vertical(|ui| {
                    ui.set_width(name_w);
                    let resp = ui.add(
                        TextEdit::singleline(&mut fan.Name)
                            .frame(false)
                            .font(bold(14.5))
                            .text_color(p.text)
                            .desired_width(name_w)
                            .margin(Margin { left: 0, right: 0, top: 1, bottom: 1 }),
                    );
                    if resp.changed() {
                        if fan.Name.chars().count() > 40 {
                            fan.Name = fan.Name.chars().take(40).collect();
                        }
                        *changed = true;
                    }
                    if resp.lost_focus() {
                        let mut v = fan.Name.trim().to_string();
                        if v.is_empty() {
                            v = fan.Id.clone();
                        }
                        if v.chars().count() > 40 {
                            v = v.chars().take(40).collect();
                        }
                        if fan.Name != v {
                            fan.Name = v;
                            *changed = true;
                        }
                    }
                    ui.add_space(0.0);
                    let info = format!("{} · {}", ctrl.map(|c| c.hardware_name.as_str()).unwrap_or("未知硬件"), fan.Id);
                    let info = elide(ui, &info, reg(10.5), name_w);
                    ui.label(RichText::new(info).font(reg(10.5)).color(p.text_muted));
                });

                ui.add_space(10.0);
                let selected = match fan.Mode {
                    FanMode::Default => 0,
                    FanMode::Manual => 1,
                    FanMode::Curve => 2,
                };
                if let Some(idx) = segmented(ui, ("mode_seg", &fan.Id), &["默认", "手动", "曲线"], selected, p) {
                    let mode = match idx {
                        0 => FanMode::Default,
                        1 => FanMode::Manual,
                        _ => FanMode::Curve,
                    };
                    if mode != fan.Mode {
                        fan.Mode = mode;
                        *changed = true;
                    }
                }
            });

            // ---- Runtime output ----
            ui.add_space(10.0);
            let rpm_text = ctrl
                .and_then(|c| c.paired_rpm)
                .map(|r| format!("{:.0} RPM", r))
                .unwrap_or_default();
            let warning = ctrl.and_then(|c| c.warning.clone()).unwrap_or_default();

            let mut output_text = String::new();
            let mut output_pct = 0.0f32;
            let mut live_text = String::new();
            let mut curve_current: Option<f32> = None;

            match fan.Mode {
                FanMode::Default => {
                    output_text = "默认".to_string();
                    output_pct = 0.0;
                }
                FanMode::Manual => {
                    output_pct = fan.ManualPercent as f32;
                    output_text = format!("{:.0}%", output_pct);
                }
                FanMode::Curve => {
                    if let Some(t) = live_temp {
                        let pct = curve::evaluate(&fan.CurvePoints, t);
                        curve_current = Some(t);
                        output_pct = pct;
                        output_text = format!("{:.0}%", pct);
                        live_text = format!("{} {}°C → 输出 {:.0}%", live_label, fmt_0_1(t), pct);
                    } else {
                        live_text = "温度源不可用，保持上次输出".to_string();
                        if let Some(o) = ctrl.and_then(|c| c.output_percent) {
                            output_pct = o;
                            output_text = format!("{:.0}%", o);
                        } else {
                            output_pct = 0.0;
                            output_text = "—".to_string();
                        }
                    }
                }
            }

            let (rect, _) = ui.allocate_exact_size(Vec2::new(inner_w, 40.0), Sense::hover());
            let painter = ui.painter();
            let value_rect = painter.text(
                Pos2::new(rect.left(), rect.top() + 2.0),
                Align2::LEFT_TOP,
                &output_text,
                bold(26.0),
                p.text,
            );
            if !rpm_text.is_empty() {
                painter.text(
                    Pos2::new(value_rect.right() + 10.0, value_rect.bottom() - 17.0),
                    Align2::LEFT_TOP,
                    &rpm_text,
                    reg(12.0),
                    p.text_secondary,
                );
            }

            // ---- Progress bar ----
            ui.add_space(6.0);
            let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(inner_w, 4.0), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(bar_rect, CornerRadius::same(2), p.track);
            let frac = (output_pct / 100.0).clamp(0.0, 1.0);
            if frac > 0.0 {
                let fill = Rect::from_min_size(bar_rect.min, Vec2::new((bar_rect.width() * frac).max(2.0), bar_rect.height()));
                painter.rect_filled(fill, CornerRadius::same(2), p.accent);
            }

            if !warning.is_empty() {
                ui.add_space(5.0);
                ui.add(
                    egui::Label::new(RichText::new(&warning).font(reg(11.0)).color(p.warn)).wrap(),
                );
            }

            ui.add_space(12.0);

            // ---- Mode specific content ----
            match fan.Mode {
                FanMode::Default => {
                    ui.add(
                        egui::Label::new(
                            RichText::new("由主板 BIOS / 硬件默认策略控制，本应用不干预输出。")
                                .font(reg(12.0))
                                .color(p.text_secondary),
                        )
                        .wrap(),
                    );
                }
                FanMode::Manual => {
                    let pct_label_w = 14.0;
                    let box_w = 58.0;
                    let gap = 10.0;
                    let slider_w = inner_w - box_w - gap - pct_label_w - 6.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);
                        let (rect, sresp) =
                            ui.allocate_exact_size(Vec2::new(slider_w, 24.0), Sense::click_and_drag());
                        let cy = rect.center().y;
                        let track = Rect::from_min_max(
                            Pos2::new(rect.left() + 7.0, cy - 2.0),
                            Pos2::new(rect.right() - 7.0, cy + 2.0),
                        );
                        let mut pct_val = fan.ManualPercent as f32;
                        if sresp.dragged() || sresp.clicked() {
                            if let Some(pos) = sresp.interact_pointer_pos() {
                                let nf = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0);
                                let v = (nf * 100.0).round();
                                if (v as f64 - fan.ManualPercent).abs() > 0.001 {
                                    fan.ManualPercent = v as f64;
                                    *changed = true;
                                    manual_edits.insert(fan.Id.clone(), format!("{:.0}", v));
                                }
                                pct_val = v;
                            }
                        }
                        let painter = ui.painter();
                        painter.rect_filled(track, CornerRadius::same(2), p.track);
                        let frac = (pct_val / 100.0).clamp(0.0, 1.0);
                        let thumb_x = track.left() + frac * track.width();
                        if frac > 0.0 {
                            let fill = Rect::from_min_max(track.min, Pos2::new(thumb_x, track.max.y));
                            painter.rect_filled(fill, CornerRadius::same(2), p.accent);
                        }
                        let thumb_col = if sresp.dragged() || sresp.hovered() { p.accent_hover } else { p.accent };
                        painter.circle_filled(Pos2::new(thumb_x, cy), 7.0, thumb_col);
                        if sresp.hovered() || sresp.dragged() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }

                        ui.add_space(gap);
                        let edit = manual_edits
                            .entry(fan.Id.clone())
                            .or_insert_with(|| format!("{:.0}", fan.ManualPercent));
                        let edit_resp = ui.add(
                            TextEdit::singleline(&mut *edit)
                                .font(reg(12.5))
                                .text_color(p.text)
                                .desired_width(box_w - 12.0)
                                .margin(Margin { left: 6, right: 6, top: 4, bottom: 4 })
                                .horizontal_align(Align::RIGHT),
                        );
                        if edit_resp.changed() {
                            let parsed = edit.trim().parse::<f64>();
                            if let Ok(v) = parsed {
                                let r = v.round().clamp(0.0, 100.0);
                                if (r - fan.ManualPercent).abs() > 0.001 {
                                    fan.ManualPercent = r;
                                    *changed = true;
                                }
                            }
                        }
                        if edit_resp.lost_focus() {
                            *edit = format!("{:.0}", fan.ManualPercent);
                        }
                        ui.add_space(6.0);
                        ui.label(RichText::new("%").font(reg(12.0)).color(p.text_secondary));
                    });
                }
                FanMode::Curve => {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);
                        let label = "温度源";
                        ui.label(RichText::new(label).font(reg(12.0)).color(p.text_secondary));
                        ui.add_space(6.0);
                        let display = options
                            .iter()
                            .find(|o| o.id == fan.TempSource)
                            .map(|o| o.label.clone())
                            .unwrap_or_else(|| format!("不可用 · {}", fan.TempSource));
                        let label_w = text_width(ui, label, reg(12.0));
                        let combo_w = (inner_w - label_w - 6.0 - 32.0).max(120.0);
                        egui::ComboBox::from_id_salt(("temp_source", &fan.Id))
                            .selected_text(RichText::new(display).font(reg(12.5)).color(p.text))
                            .width(combo_w)
                            .height(280.0)
                            .show_ui(ui, |ui| {
                                for opt in options {
                                    let selected = opt.id == fan.TempSource;
                                    if ui
                                        .selectable_label(selected, RichText::new(&opt.label).font(reg(12.5)))
                                        .clicked()
                                        && !selected
                                    {
                                        fan.TempSource = opt.id.clone();
                                        *changed = true;
                                    }
                                }
                            });
                    });
                    ui.add_space(8.0);
                    let frame_resp = Frame::new()
                        .fill(p.surface_alt)
                        .stroke(Stroke::new(1.0, p.border_soft))
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(Margin::same(2))
                        .show(ui, |ui| {
                            curve_editor(ui, fan, state, curve_current, p, changed);
                        });
                    let _ = frame_resp;
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("拖拽节点 · 双击空白添加 · 右键删除")
                                .font(reg(10.5))
                                .color(p.text_muted),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if !live_text.is_empty() {
                                ui.label(RichText::new(&live_text).font(reg(11.5)).color(p.text_secondary));
                            }
                        });
                    });
                }
            }
        });
        },
    );
}

fn seg_opt_width(ui: &Ui, text: &str) -> f32 {
    text_width(ui, text, reg(12.0)) + 24.0
}

fn parse_hex_color(s: &str) -> Option<Color32> {
    let t = s.trim().trim_start_matches('#');
    if t.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&t[0..2], 16).ok()?;
    let g = u8::from_str_radix(&t[2..4], 16).ok()?;
    let b = u8::from_str_radix(&t[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

fn store_chip(ui: &mut Ui, id_salt: &str, label: &str, selected: bool, p: &Palette) -> bool {
    let w = text_width(ui, label, reg(12.0)) + 26.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::click());
    let painter = ui.painter().clone();
    if selected {
        painter.rect_filled(rect, CornerRadius::same(14), p.accent);
    } else if resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(14), p.surface_hover);
        painter.rect_stroke(
            rect,
            CornerRadius::same(14),
            Stroke::new(1.0, p.border_strong),
            StrokeKind::Inside,
        );
    } else {
        painter.rect_filled(rect, CornerRadius::same(14), p.surface_alt);
        painter.rect_stroke(
            rect,
            CornerRadius::same(14),
            Stroke::new(1.0, p.border_soft),
            StrokeKind::Inside,
        );
    }
    let fg = if selected {
        Color32::WHITE
    } else if resp.hovered() {
        p.text
    } else {
        p.text_secondary
    };
    painter.text(rect.center(), Align2::CENTER_CENTER, label, reg(12.0), fg);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let _ = id_salt;
    resp.clicked()
}

fn segmented(ui: &mut Ui, id_salt: impl std::hash::Hash, options: &[&str], selected: usize, p: &Palette) -> Option<usize> {
    let widths: Vec<f32> = options.iter().map(|o| seg_opt_width(ui, o)).collect();
    let total_w: f32 = 4.0 + widths.iter().sum::<f32>();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total_w, 31.0), Sense::hover());
    let painter = ui.painter().clone();
    painter.rect_filled(rect, CornerRadius::same(4), p.surface_alt);
    painter.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, p.border_soft), StrokeKind::Inside);

    let mut clicked = None;
    let mut x = rect.left() + 2.0 + 1.0;
    let y = rect.top() + 3.0;
    let h = 25.0;
    for (i, opt) in options.iter().enumerate() {
        let w = widths[i];
        let opt_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h));
        let resp = ui.interact(opt_rect, ui.id().with((&id_salt, i)), Sense::click());
        if i == selected {
            painter.rect_filled(opt_rect, CornerRadius::same(3), p.accent);
        } else if resp.hovered() {
            painter.rect_filled(opt_rect, CornerRadius::same(3), p.surface_hover);
        }
        let color = if i == selected {
            Color32::from_rgb(0xFF, 0xFF, 0xFF)
        } else if resp.hovered() {
            p.text
        } else {
            p.text_secondary
        };
        painter.text(opt_rect.center(), Align2::CENTER_CENTER, *opt, reg(12.0), color);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() {
            clicked = Some(i);
        }
        x += w;
    }
    clicked
}

enum IconKind {
    Reset,
    Folder,
}

fn solid_button_enabled(ui: &mut Ui, label: &str, fill: Color32, p: &Palette, enabled: bool) -> Response {
    let text_w = text_width(ui, label, reg(12.5));
    solid_button_sized(ui, label, fill, p, enabled, text_w + 24.0, 30.0)
}

fn solid_button_sized(
    ui: &mut Ui,
    label: &str,
    fill: Color32,
    p: &Palette,
    enabled: bool,
    w: f32,
    height: f32,
) -> Response {
    let text_w = text_width(ui, label, reg(12.5));
    let w = w.max(text_w + 24.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, height), sense);
    let painter = ui.painter().clone();
    let (bg, fg) = if !enabled {
        (p.track, p.text_muted)
    } else if resp.is_pointer_button_down_on() {
        (scale_color(fill, 0.8), Color32::WHITE)
    } else if resp.hovered() {
        (scale_color(fill, 1.12), Color32::WHITE)
    } else {
        (fill, Color32::WHITE)
    };
    painter.rect_filled(rect, CornerRadius::same(4), bg);
    if enabled && resp.hovered() {
        painter.rect_stroke(
            rect,
            CornerRadius::same(4),
            Stroke::new(1.0, p.text_secondary),
            StrokeKind::Inside,
        );
    }
    painter.text(rect.center(), Align2::CENTER_CENTER, label, reg(12.5), fg);
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn scale_color(c: Color32, f: f32) -> Color32 {
    let ch = |v: u8| (v as f32 * f).clamp(0.0, 255.0) as u8;
    Color32::from_rgb(ch(c.r()), ch(c.g()), ch(c.b()))
}

fn danger_flat_button(ui: &mut Ui, label: &str, p: &Palette) -> Response {
    let text_w = text_width(ui, label, reg(12.0));
    let w = text_w + 24.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
    let painter = ui.painter().clone();
    let (bg, border, fg) = if resp.is_pointer_button_down_on() {
        (p.warn_soft, p.danger, p.danger)
    } else if resp.hovered() {
        (p.warn_soft, p.danger, p.danger)
    } else {
        (Color32::TRANSPARENT, p.border_strong, p.text_secondary)
    };
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(4), bg);
    }
    painter.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, border), StrokeKind::Inside);
    painter.text(rect.center(), Align2::CENTER_CENTER, label, reg(12.0), fg);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn source_pill(ui: &mut Ui, text: &str, p: &Palette) {
    let w = text_width(ui, text, reg(10.5)) + 14.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 18.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(9), p.surface);
    painter.rect_stroke(
        rect,
        CornerRadius::same(9),
        Stroke::new(1.0, p.border_strong),
        StrokeKind::Inside,
    );
    painter.text(rect.center(), Align2::CENTER_CENTER, text, reg(10.5), p.text_muted);
}

fn check_box(ui: &mut Ui, checked: bool, p: &Palette) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(18.0, 18.0), Sense::click());
    let painter = ui.painter().clone();
    let radius = CornerRadius::same(3);
    if checked {
        let fill = if resp.is_pointer_button_down_on() {
            p.accent_pressed
        } else if resp.hovered() {
            p.accent_hover
        } else {
            p.accent
        };
        painter.rect_filled(rect, radius, fill);
        painter.add(Shape::line(
            vec![
                Pos2::new(rect.left() + 4.4, rect.center().y + 0.2),
                Pos2::new(rect.left() + 7.6, rect.center().y + 3.5),
                Pos2::new(rect.right() - 4.2, rect.center().y - 3.6),
            ],
            Stroke::new(1.8, Color32::WHITE),
        ));
    } else {
        let bg = if resp.hovered() {
            p.surface_hover
        } else {
            p.surface
        };
        painter.rect_filled(rect, radius, bg);
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(
                1.0,
                if resp.hovered() {
                    p.accent
                } else {
                    p.border_strong
                },
            ),
            StrokeKind::Inside,
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn flat_button(ui: &mut Ui, label: &str, icon: Option<IconKind>, p: &Palette) -> Response {
    let text_w = text_width(ui, label, reg(12.5));
    let icon_w = if icon.is_some() { 13.0 + 7.0 } else { 0.0 };
    let w = 12.0 + icon_w + text_w + 12.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
    let painter = ui.painter().clone();
    let (bg, border) = if resp.is_pointer_button_down_on() {
        (p.selection, p.accent)
    } else if resp.hovered() {
        (p.surface_hover, p.accent)
    } else {
        (Color32::TRANSPARENT, p.border_strong)
    };
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(4), bg);
    }
    painter.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, border), StrokeKind::Inside);
    let mut tx = rect.left() + 12.0;
    if let Some(kind) = icon {
        let ic = Pos2::new(tx + 6.5, rect.center().y);
        let col = if resp.hovered() { p.accent } else { p.text_secondary };
        match kind {
            IconKind::Reset => draw_reset(&painter, ic, col),
            IconKind::Folder => {
                let r = Rect::from_center_size(ic, Vec2::new(12.0, 9.0));
                painter.rect_stroke(r, CornerRadius::same(1), Stroke::new(1.3, col), StrokeKind::Inside);
            }
        }
        tx += 13.0 + 7.0;
    }
    painter.text(
        Pos2::new(tx, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        reg(12.5),
        if resp.hovered() { p.text } else { p.text_secondary },
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn settings_card(ui: &mut Ui, p: &Palette, add_contents: impl FnOnce(&mut Ui)) {
    let outer_w = ui.available_width();
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
        Frame::new()
            .fill(p.surface)
            .stroke(Stroke::new(1.0, p.border_soft))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(Margin { left: 18, right: 18, top: 16, bottom: 16 })
            .show(ui, |ui| {
                ui.set_width((outer_w - 38.0).max(200.0));
                add_contents(ui);
            });
    });
}

fn paint_wall_tile(
    ui: &mut Ui,
    tex: Option<&egui::TextureHandle>,
    label: &str,
    selected: bool,
    w: f32,
    h: f32,
    p: &Palette,
    plus_placeholder: bool,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let painter = ui.painter().clone();
    let radius = CornerRadius::same(5);
    painter.rect_filled(rect, radius, p.surface_alt);
    let img_rect = Rect::from_min_max(
        rect.min + Vec2::new(3.0, 3.0),
        Pos2::new(rect.right() - 3.0, rect.bottom() - 24.0),
    );
    if let Some(t) = tex {
        let uv = wallpaper::cover_uv(t.size_vec2(), img_rect.size());
        painter.image(t.id(), img_rect, uv, Color32::WHITE);
        if resp.hovered() && !selected {
            painter.rect_filled(
                img_rect,
                CornerRadius::same(3),
                Color32::from_rgba_unmultiplied(255, 255, 255, 14),
            );
        }
    } else {
        let bg = if p.is_dark {
            Color32::from_rgb(0x0D, 0x10, 0x15)
        } else {
            Color32::from_rgb(0xE8, 0xEC, 0xF3)
        };
        painter.rect_filled(img_rect, CornerRadius::same(3), bg);
        let c = img_rect.center();
        let col = p.text_muted;
        if plus_placeholder {
            painter.line_segment(
                [Pos2::new(c.x - 10.0, c.y), Pos2::new(c.x + 10.0, c.y)],
                Stroke::new(1.6, col),
            );
            painter.line_segment(
                [Pos2::new(c.x, c.y - 10.0), Pos2::new(c.x, c.y + 10.0)],
                Stroke::new(1.6, col),
            );
        } else {
            let r = Rect::from_center_size(c, Vec2::new(22.0, 16.0));
            painter.rect_stroke(
                r,
                CornerRadius::same(2),
                Stroke::new(1.3, col),
                StrokeKind::Inside,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x - 16.0, c.y - 10.0),
                    Pos2::new(c.x + 16.0, c.y + 10.0),
                ],
                Stroke::new(1.3, col),
            );
            painter.circle_stroke(
                Pos2::new(c.x - 5.0, c.y - 3.0),
                2.2,
                Stroke::new(1.1, col),
            );
        }
    }
    painter.rect_stroke(
        img_rect,
        CornerRadius::same(3),
        Stroke::new(1.0, p.border_soft),
        StrokeKind::Inside,
    );
    let border = if selected {
        Stroke::new(1.5, p.accent)
    } else if resp.hovered() {
        Stroke::new(1.0, p.border_strong)
    } else {
        Stroke::new(1.0, p.border_soft)
    };
    painter.rect_stroke(rect, radius, border, StrokeKind::Inside);
    if selected {
        let bc = Pos2::new(img_rect.right() - 13.0, img_rect.top() + 13.0);
        painter.circle_filled(bc, 8.0, p.accent);
        painter.line_segment(
            [
                Pos2::new(bc.x - 3.5, bc.y + 0.3),
                Pos2::new(bc.x - 0.8, bc.y + 3.0),
            ],
            Stroke::new(1.5, Color32::WHITE),
        );
        painter.line_segment(
            [
                Pos2::new(bc.x - 0.8, bc.y + 3.0),
                Pos2::new(bc.x + 3.8, bc.y - 2.6),
            ],
            Stroke::new(1.5, Color32::WHITE),
        );
    }
    painter.text(
        Pos2::new(rect.center().x, rect.bottom() - 11.5),
        Align2::CENTER_CENTER,
        label,
        if selected { bold(11.5) } else { reg(11.5) },
        if selected { p.text } else { p.text_secondary },
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.clicked()
}

fn wallpaper_key(cfg: &AppConfig) -> String {
    match cfg.Wallpaper.as_str() {
        "" | "none" => String::new(),
        "custom" => {
            let path = cfg.WallpaperPath.trim();
            if path.is_empty() {
                String::new()
            } else {
                format!("custom|{}", path)
            }
        }
        other => other.to_string(),
    }
}

fn two_col_cards(ui: &mut Ui, p: &Palette, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) {
    let gap = 12.0;
    let avail = ui.available_width();
    if avail < 900.0 {
        settings_card(ui, p, left);
        ui.add_space(gap);
        settings_card(ui, p, right);
    } else {
        let w = ((avail - gap) / 2.0).floor();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
            ui.allocate_ui_with_layout(Vec2::new(w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(w);
                settings_card(ui, p, left);
            });
            ui.allocate_ui_with_layout(Vec2::new(w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(w);
                settings_card(ui, p, right);
            });
        });
    }
}

fn cpuz_card(ui: &mut Ui, p: &Palette, title: &str, rows: &[(&str, String)]) {
    settings_card(ui, p, |ui| {
        ui.label(RichText::new(title).font(bold(13.5)).color(p.text));
        ui.add_space(6.0);
        if ui.available_width() >= 900.0 {
            info_grid(ui, p, rows, 2, 112.0);
        } else {
            info_rows(ui, p, rows);
        }
    });
}

fn info_grid(ui: &mut Ui, p: &Palette, rows: &[(&str, String)], cols: usize, label_w: f32) {
    let gap = 28.0;
    let avail = ui.available_width();
    let cols = cols.max(1);
    let cell_w = ((avail - gap * (cols - 1) as f32) / cols as f32).max(180.0);
    let val_w = (cell_w - label_w).max(40.0);
    for chunk in rows.chunks(cols) {
        let mut row_h = 28.0f32;
        for (_, value) in chunk {
            let tw = text_width(ui, value, reg(12.5));
            if tw > val_w {
                let lines = (tw / val_w).ceil();
                row_h = row_h.max(lines * 17.0 + 11.0);
            }
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
            for (label, value) in chunk {
                ui.allocate_ui_with_layout(
                    Vec2::new(cell_w, row_h),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_width(cell_w);
                        ui.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);
                        fixed_cell(ui, label_w, row_h, |ui| {
                            ui.label(RichText::new(*label).font(reg(12.0)).color(p.text_secondary));
                        });
                        fixed_cell(ui, val_w, row_h, |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(value).font(reg(12.5)).color(p.text))
                                    .wrap(),
                            );
                        });
                    },
                );
            }
        });
    }
}

fn fixed_cell(ui: &mut Ui, w: f32, h: f32, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(Vec2::new(w, h), Layout::left_to_right(Align::Center), |ui| {
        ui.set_width(w);
        if h > 0.0 {
            ui.set_min_height(h);
        }
        add(ui);
    });
}

fn info_rows(ui: &mut Ui, p: &Palette, rows: &[(&str, String)]) {
    let label_w = 140.0;
    let avail = ui.available_width();
    let val_w = (avail - label_w).max(50.0);
    for (label, value) in rows {
        let mut row_h = 28.0f32;
        let tw = text_width(ui, value, reg(12.5));
        if tw > val_w {
            row_h = row_h.max((tw / val_w).ceil() * 17.0 + 11.0);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);
            fixed_cell(ui, label_w, row_h, |ui| {
                ui.label(RichText::new(*label).font(reg(12.0)).color(p.text_secondary));
            });
            fixed_cell(ui, val_w, row_h, |ui| {
                ui.add(
                    egui::Label::new(RichText::new(value).font(reg(12.5)).color(p.text)).wrap(),
                );
            });
        });
    }
}

fn paint_bench_stage(
    painter: &egui::Painter,
    rect: Rect,
    label: &str,
    progress: f32,
    active: bool,
    p: &Palette,
) {
    let prog = progress.clamp(0.0, 1.0);
    let done = prog >= 0.999 && !active;
    let label_color = if done || active { p.text } else { p.text_muted };
    painter.text(
        Pos2::new(rect.left(), rect.top() + 7.0),
        Align2::LEFT_CENTER,
        label,
        reg(12.0),
        label_color,
    );
    let (status, status_color) = if done {
        ("完成".to_string(), p.success)
    } else if active {
        (format!("{:.0}%", prog * 100.0), p.accent)
    } else {
        ("等待".to_string(), p.text_muted)
    };
    painter.text(
        Pos2::new(rect.right(), rect.top() + 7.0),
        Align2::RIGHT_CENTER,
        status,
        reg(11.0),
        status_color,
    );
    let bar = Rect::from_min_size(
        Pos2::new(rect.left(), rect.top() + 23.0),
        Vec2::new(rect.width(), 4.0),
    );
    painter.rect_filled(bar, CornerRadius::same(2), p.track);
    if prog > 0.0 {
        let w = (bar.width() * prog).max(3.0).min(bar.width());
        painter.rect_filled(
            Rect::from_min_size(bar.min, Vec2::new(w, 4.0)),
            CornerRadius::same(2),
            if done { p.success } else { p.accent },
        );
    }
}

fn render_bench_result_cards(ui: &mut Ui, r: &BenchReport, p: &Palette) {
    let gap = 10.0;
    let avail = ui.available_width();
    let card_w = ((avail - gap * 4.0) / 5.0).floor().max(150.0);
    let gpu_lines = if r.gpu_score > 0 {
        vec![
            format!("算力 {:.1} GFLOPS", r.gpu_flops_gflops),
            format!("显存 {:.1} GB/s · 权重 20%", r.gpu_mem_gbps),
        ]
    } else {
        vec![
            "本次未完成 GPU 测试".to_string(),
            "不可用时权重不计入综合分".to_string(),
        ]
    };
    let cards: Vec<(&str, String, Vec<String>)> = vec![
        (
            "CPU 单核",
            format!("{}", r.cpu_single_score),
            vec![
                format!("吞吐 {:.1} Mops/s", r.cpu_single_mops),
                format!("3 轮中位数 · 波动 ±{:.1}%", r.cpu_single_spread_pct),
                "单线程 · 权重 15%".to_string(),
            ],
        ),
        (
            "CPU 多核",
            format!("{}", r.cpu_multi_score),
            vec![
                format!("吞吐 {:.1} Mops/s", r.cpu_multi_mops),
                format!("{} 线程 · 波动 ±{:.1}%", r.cores, r.cpu_multi_spread_pct),
                "3 轮中位数 · 权重 30%".to_string(),
            ],
        ),
        (
            "GPU 算力",
            if r.gpu_score > 0 {
                format!("{}", r.gpu_score)
            } else {
                "—".to_string()
            },
            gpu_lines,
        ),
        (
            "内存",
            format!("{}", r.mem_score),
            vec![
                format!("带宽 {:.1} GB/s", r.mem_bandwidth_gbps),
                format!("延迟 {:.0} ns · 权重 10%", r.mem_latency_ns),
            ],
        ),
        (
            "硬盘",
            format!("{}", r.disk_score),
            vec![
                format!(
                    "顺序 读 {:.0} / 写 {:.0} MB/s",
                    r.disk_seq_read_mbs, r.disk_seq_write_mbs
                ),
                format!(
                    "4K 随机 读 {:.0} / 写 {:.0} IOPS",
                    r.disk_rand_read_iops, r.disk_rand_write_iops
                ),
            ],
        ),
    ];
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
        for (title, score, lines) in &cards {
            ui.allocate_ui_with_layout(
                Vec2::new(card_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(card_w);
                    Frame::new()
                        .fill(p.surface)
                        .stroke(Stroke::new(1.0, p.border_soft))
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(Margin {
                            left: 14,
                            right: 14,
                            top: 13,
                            bottom: 13,
                        })
                        .show(ui, |ui| {
                            ui.set_width((card_w - 30.0).max(80.0));
                            ui.set_min_height(96.0);
                            ui.label(RichText::new(*title).font(bold(12.0)).color(p.text_secondary));
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(score.as_str())
                                        .font(bold(26.0))
                                        .color(p.text),
                                );
                                ui.add_space(2.0);
                                ui.vertical(|ui| {
                                    ui.add_space(10.0);
                                    ui.label(RichText::new("分").font(reg(11.0)).color(p.text_muted));
                                });
                            });
                            ui.add_space(4.0);
                            for line in lines {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(line).font(reg(11.5)).color(p.text_secondary),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                },
            );
        }
    });
}

fn bench_detail_rows(r: &BenchReport) -> Vec<(&'static str, String)> {
    let mut rows = vec![
        ("处理器", r.cpu_name.clone()),
        (
            "显卡",
            if r.gpu_name.trim().is_empty() {
                "—".to_string()
            } else {
                r.gpu_name.clone()
            },
        ),
        ("测试时间", r.time.clone()),
        ("逻辑线程", format!("{} 线程", r.cores)),
        ("内存容量", r.total_memory.clone()),
        (
            "测试磁盘",
            format!(
                "{} · {}",
                r.disk_drive,
                if r.disk_model.trim().is_empty() {
                    "未知磁盘"
                } else {
                    r.disk_model.as_str()
                }
            ),
        ),
        (
            "GPU 算力",
            if r.gpu_score > 0 {
                format!("{:.1} GFLOPS", r.gpu_flops_gflops)
            } else {
                "—".to_string()
            },
        ),
        (
            "显存带宽",
            if r.gpu_score > 0 {
                format!("{:.1} GB/s", r.gpu_mem_gbps)
            } else {
                "—".to_string()
            },
        ),
        (
            "CPU 单核波动",
            if r.cpu_single_spread_pct > 0.0 {
                format!("±{:.1}%（3 轮取中位数）", r.cpu_single_spread_pct)
            } else {
                "—（旧记录未采样）".to_string()
            },
        ),
        (
            "CPU 多核波动",
            if r.cpu_multi_spread_pct > 0.0 {
                format!("±{:.1}%（3 轮取中位数）", r.cpu_multi_spread_pct)
            } else {
                "—（旧记录未采样）".to_string()
            },
        ),
        (
            "测试方法",
            "CPU/内存 3 轮取中位数 · GPU 2 轮取中位数 · 磁盘 256MB 顺序 + 4K QD1 随机"
                .to_string(),
        ),
        (
            "峰值 CPU 温度",
            r.peak_cpu_temp
                .map(|v| format!("{:.1} °C", v))
                .unwrap_or_else(|| "—".to_string()),
        ),
        (
            "峰值风扇转速",
            r.peak_fan_rpm
                .map(|v| format!("{:.0} RPM", v))
                .unwrap_or_else(|| "—".to_string()),
        ),
        (
            "评分权重",
            "CPU 单核 15% · 多核 30% · GPU 20% · 内存 10% · 硬盘 25%".to_string(),
        ),
        (
            "评分算法",
            if r.scoring_version >= 2 {
                "v2（多轮中位数 + 缓存外显存带宽 + 归一化子项）".to_string()
            } else {
                "v1（旧版记录，不可与 v2 直接比较）".to_string()
            },
        ),
    ];
    if let Some(note) = &r.gpu_note {
        if !note.trim().is_empty() {
            rows.push(("GPU 说明", note.clone()));
        }
    }
    rows
}

fn bench_history_table(
    ui: &mut Ui,
    p: &Palette,
    history: &[BenchReport],
    selected: usize,
    clicked: &mut Option<usize>,
) {
    let card_w = ui.available_width();
    let pad = 14.0;
    let avail = (card_w - pad * 2.0).max(500.0);
    let w_time = 160.0;
    let w_total = 70.0;
    let w_single = 82.0;
    let w_multi = 82.0;
    let w_gpu = 62.0;
    let w_mem = 68.0;
    let w_disk = 68.0;
    let _w_drive = (avail - w_time - w_total - w_single - w_multi - w_gpu - w_mem - w_disk).max(60.0);

    let (hrect, _) = ui.allocate_exact_size(Vec2::new(card_w, 28.0), Sense::hover());
    {
        let painter = ui.painter();
        let ty = hrect.center().y;
        let mut x = hrect.left() + pad;
        painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, "测试时间", bold(11.5), p.text_secondary);
        x += w_time;
        painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, "综合", bold(11.5), p.text_secondary);
        x += w_total;
        painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, "CPU 单核", bold(11.5), p.text_secondary);
        x += w_single;
        painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, "CPU 多核", bold(11.5), p.text_secondary);
        x += w_multi;
        painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, "GPU", bold(11.5), p.text_secondary);
        x += w_gpu;
        painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, "内存", bold(11.5), p.text_secondary);
        x += w_mem;
        painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, "硬盘", bold(11.5), p.text_secondary);
        x += w_disk;
        painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, "磁盘", bold(11.5), p.text_secondary);
        painter.line_segment(
            [
                Pos2::new(hrect.left(), hrect.bottom() - 0.5),
                Pos2::new(hrect.right(), hrect.bottom() - 0.5),
            ],
            Stroke::new(1.0, p.border_soft),
        );
    }

    egui::ScrollArea::vertical()
        .id_salt("bench_history_scroll")
        .max_height(272.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (i, r) in history.iter().enumerate() {
                let row_w = ui.available_width();
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, 34.0), Sense::click());
                let painter = ui.painter();
                if i == selected {
                    painter.rect_filled(rect, CornerRadius::same(2), p.selection);
                } else if resp.hovered() {
                    painter.rect_filled(rect, CornerRadius::same(2), p.surface_hover);
                }
                let ty = rect.center().y;
                let mut x = rect.left() + pad;
                painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, &r.time, reg(12.0), p.text_secondary);
                x += w_time;
                painter.text(
                    Pos2::new(x, ty),
                    Align2::LEFT_CENTER,
                    format!("{}", r.total_score),
                    bold(13.0),
                    p.accent,
                );
                x += w_total;
                painter.text(
                    Pos2::new(x, ty),
                    Align2::LEFT_CENTER,
                    format!("{}", r.cpu_single_score),
                    reg(12.0),
                    p.text_secondary,
                );
                x += w_single;
                painter.text(
                    Pos2::new(x, ty),
                    Align2::LEFT_CENTER,
                    format!("{}", r.cpu_multi_score),
                    reg(12.0),
                    p.text_secondary,
                );
                x += w_multi;
                painter.text(
                    Pos2::new(x, ty),
                    Align2::LEFT_CENTER,
                    if r.gpu_score > 0 {
                        format!("{}", r.gpu_score)
                    } else {
                        "—".to_string()
                    },
                    reg(12.0),
                    if r.gpu_score > 0 {
                        p.text_secondary
                    } else {
                        p.text_muted
                    },
                );
                x += w_gpu;
                painter.text(
                    Pos2::new(x, ty),
                    Align2::LEFT_CENTER,
                    format!("{}", r.mem_score),
                    reg(12.0),
                    p.text_secondary,
                );
                x += w_mem;
                painter.text(
                    Pos2::new(x, ty),
                    Align2::LEFT_CENTER,
                    format!("{}", r.disk_score),
                    reg(12.0),
                    p.text_secondary,
                );
                x += w_disk;
                painter.text(Pos2::new(x, ty), Align2::LEFT_CENTER, &r.disk_drive, reg(12.0), p.text_muted);
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    *clicked = Some(i);
                }
                painter.line_segment(
                    [
                        Pos2::new(rect.left(), rect.bottom() - 0.5),
                        Pos2::new(rect.right(), rect.bottom() - 0.5),
                    ],
                    Stroke::new(1.0, p.border_soft),
                );
            }
        });
}

fn sparkline(ui: &mut Ui, hist: &[f32], p: &Palette, width: f32, height: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width.max(40.0), height), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(2), p.surface_alt);
    if hist.len() < 2 {
        return;
    }
    let mut lo = f32::INFINITY;
    let mut hi = f32::NEG_INFINITY;
    for &v in hist {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    if (hi - lo).abs() < 1e-6 {
        let pad = if hi.abs() > 1e-6 { hi.abs() * 0.1 } else { 1.0 };
        lo -= pad;
        hi += pad;
    }
    let n = hist.len();
    let inner_w = rect.width() - 4.0;
    let inner_h = rect.height() - 4.0;
    let pts: Vec<Pos2> = hist
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let x = rect.left() + 2.0 + inner_w * i as f32 / (n - 1) as f32;
            let y = rect.bottom() - 2.0 - inner_h * (v - lo) / (hi - lo);
            Pos2::new(x, y)
        })
        .collect();
    painter.add(Shape::line(pts, Stroke::new(1.3, p.accent)));
}

fn render_device_section(ui: &mut Ui, d: &DeviceInfo, p: &Palette, width: f32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(&d.group).font(bold(11.0)).color(p.accent));
        ui.add_space(2.0);
        ui.label(RichText::new(&d.type_text).font(reg(10.5)).color(p.text_muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let ident = elide(ui, &d.identifier, reg(10.0), width * 0.5);
            ui.label(RichText::new(ident).font(reg(10.0)).color(p.text_muted));
        });
    });
    ui.add_space(2.0);
    let name = elide(ui, &d.name, bold(15.0), width);
    ui.label(RichText::new(name).font(bold(15.0)).color(p.text));
    if !d.summary.is_empty() {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
            for (label, count) in &d.summary {
                Frame::new()
                    .fill(p.surface_alt)
                    .stroke(Stroke::new(1.0, p.border_soft))
                    .corner_radius(CornerRadius::same(3))
                    .inner_margin(Margin {
                        left: 6,
                        right: 6,
                        top: 2,
                        bottom: 2,
                    })
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("{} {}", label, count))
                                .font(reg(10.5))
                                .color(p.text_secondary),
                        );
                    });
            }
        });
    }
    if !d.key_readings.is_empty() {
        ui.add_space(6.0);
        let label_w = (width * 0.56).clamp(90.0, 240.0);
        for (label, value) in &d.key_readings {
            ui.horizontal(|ui| {
                let shown = elide(ui, label, reg(11.5), label_w);
                ui.label(RichText::new(shown).font(reg(11.5)).color(p.text_secondary));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(2.0);
                    ui.label(RichText::new(value).font(bold(11.5)).color(p.text));
                });
            });
        }
        if d.extra_count > 0 {
            ui.add_space(2.0);
            ui.label(
                RichText::new(format!("另有 {} 项传感器数据", d.extra_count))
                    .font(reg(10.5))
                    .color(p.text_muted),
            );
        }
    }
}

fn fmt_temp(v: f32) -> String {
    format!("{:.1} °C", v)
}

fn fmt_freq_mhz(v: f32) -> String {
    if v >= 1000.0 {
        format!("{:.2} GHz", v / 1000.0)
    } else {
        format!("{:.0} MHz", v)
    }
}

fn fmt_uptime(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    if days > 0 {
        format!("{} 天 {} 小时 {} 分钟", days, hours, mins)
    } else if hours > 0 {
        format!("{} 小时 {} 分钟", hours, mins)
    } else {
        format!("{} 分钟", mins)
    }
}

fn max_temp_in_group(s: &Snapshot, group: &str) -> Option<f32> {
    s.temps
        .iter()
        .filter(|t| t.group == group)
        .filter_map(|t| t.value)
        .filter(|v| *v > 0.0 && *v < 150.0)
        .fold(None, |acc: Option<f32>, v| {
            Some(acc.map(|a| a.max(v)).unwrap_or(v))
        })
}

fn max_fan_rpm(s: &Snapshot) -> Option<f32> {
    s.fans
        .iter()
        .filter_map(|f| f.value)
        .filter(|v| *v > 0.0 && *v < 20_000.0)
        .fold(None, |acc: Option<f32>, v| {
            Some(acc.map(|a| a.max(v)).unwrap_or(v))
        })
}

fn fmt_disk_summary(d: &DiskInfo) -> String {
    let mut parts: Vec<String> = Vec::new();
    let model = d.model.trim();
    if !model.is_empty() {
        parts.push(model.to_string());
    }
    if d.size_bytes > 0 {
        parts.push(fmt_bytes(d.size_bytes));
    }
    let bus = d.bus.trim();
    if !bus.is_empty() {
        parts.push(bus.to_string());
    }
    let media = d.media.trim();
    if !media.is_empty() {
        parts.push(media.to_string());
    }
    let letters = d.letters.trim();
    if !letters.is_empty() {
        parts.push(format!("盘符 {}", letters));
    }
    parts.push(format!("健康 {}", d.health.label()));
    if let Some(t) = d.temperature {
        parts.push(fmt_temp(t));
    }
    if let Some(l) = d.life_percent {
        parts.push(format!("剩余寿命 {:.0}%", l));
    }
    parts.join(" · ")
}

fn curve_editor(ui: &mut Ui, fan: &mut FanConfig, state: &mut CurveState, live_temp: Option<f32>, p: &Palette, changed: &mut bool) {
    let width = ui.available_width();
    let (resp, painter) = ui.allocate_painter(Vec2::new(width, 166.0), Sense::click_and_drag());
    let rect = resp.rect;
    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + 34.0, rect.top() + 10.0),
        Pos2::new(rect.right() - 12.0, rect.bottom() - 20.0),
    );

    let map_x = |t: f32| plot.left() + (t.clamp(0.0, 100.0) / 100.0) * plot.width();
    let map_y = |pct: f32| plot.bottom() - (pct.clamp(0.0, 100.0) / 100.0) * plot.height();
    let unmap_x = |x: f32| ((x - plot.left()) / plot.width() * 100.0).clamp(0.0, 100.0);
    let unmap_y = |y: f32| ((plot.bottom() - y) / plot.height() * 100.0).clamp(0.0, 100.0);

    let hit = |pos: Pos2, pts: &[CurvePoint]| -> Option<usize> {
        pts.iter().position(|pt| {
            let ppos = Pos2::new(map_x(pt.Temp as f32), map_y(pt.Percent as f32));
            ppos.distance(pos) <= 11.0
        })
    };

    // ---- Interaction ----
    let ptr = resp.interact_pointer_pos();
    if resp.drag_started() {
        if let Some(pos) = ptr {
            state.drag = hit(pos, &fan.CurvePoints);
        }
    }
    if resp.dragged() {
        if state.drag.is_none() {
            if let Some(pos) = ptr {
                state.drag = hit(pos, &fan.CurvePoints);
            }
        }
        if let (Some(i), Some(pos)) = (state.drag, ptr) {
            if i < fan.CurvePoints.len() {
                let min_t = if i > 0 { fan.CurvePoints[i - 1].Temp + 1.0 } else { 0.0 };
                let max_t = if i + 1 < fan.CurvePoints.len() {
                    fan.CurvePoints[i + 1].Temp - 1.0
                } else {
                    100.0
                };
                let raw_t = unmap_x(pos.x).round() as f64;
                let t = if min_t <= max_t {
                    raw_t.clamp(min_t, max_t)
                } else {
                    fan.CurvePoints[i].Temp
                };
                let pct = unmap_y(pos.y).round() as f64;
                if (fan.CurvePoints[i].Temp - t).abs() > 0.001 || (fan.CurvePoints[i].Percent - pct).abs() > 0.001 {
                    fan.CurvePoints[i].Temp = t;
                    fan.CurvePoints[i].Percent = pct;
                    *changed = true;
                }
            }
        }
    }
    if resp.drag_stopped() {
        state.drag = None;
    }
    if resp.double_clicked() {
        if let Some(pos) = ptr {
            if plot.contains(pos) && fan.CurvePoints.len() < 12 {
                if hit(pos, &fan.CurvePoints).is_none() {
                    let t = unmap_x(pos.x).round();
                    let pct = unmap_y(pos.y).round();
                    if !fan.CurvePoints.iter().any(|pt| (pt.Temp as f32 - t).abs() < 2.0) {
                        fan.CurvePoints.push(CurvePoint::new(t as f64, pct as f64));
                        fan.CurvePoints.sort_by(|a, b| a.Temp.partial_cmp(&b.Temp).unwrap_or(std::cmp::Ordering::Equal));
                        if let Some(idx) = fan.CurvePoints.iter().position(|pt| (pt.Temp as f32 - t).abs() < 0.001) {
                            state.drag = Some(idx);
                        }
                        *changed = true;
                    }
                }
            }
        }
    }
    if resp.secondary_clicked() {
        if let Some(pos) = ptr {
            if fan.CurvePoints.len() > 2 {
                if let Some(i) = hit(pos, &fan.CurvePoints) {
                    fan.CurvePoints.remove(i);
                    state.drag = None;
                    state.hover = None;
                    *changed = true;
                }
            }
        }
    }

    // Hover tracking
    let hover_pos = ui.ctx().pointer_hover_pos().filter(|pos| rect.contains(*pos));
    if resp.dragged() {
        state.hover = None;
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    } else {
        state.hover = hover_pos.and_then(|pos| hit(pos, &fan.CurvePoints));
        if state.hover.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }

    // ---- Painting ----
    // Grid
    let grid_stroke = Stroke::new(1.0, p.curve_grid);
    for t in (0..=100).step_by(20) {
        let x = map_x(t as f32);
        painter.line_segment([Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())], grid_stroke);
        painter.text(
            Pos2::new(x, plot.bottom() + 10.0),
            Align2::CENTER_CENTER,
            format!("{}", t),
            reg(10.0),
            p.text_secondary,
        );
    }
    for pct in [0, 25, 50, 75, 100] {
        let y = map_y(pct as f32);
        painter.line_segment([Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)], grid_stroke);
        painter.text(
            Pos2::new(plot.left() - 7.0, y),
            Align2::RIGHT_CENTER,
            format!("{}", pct),
            reg(10.0),
            p.text_secondary,
        );
    }

    // Axes
    let axis_stroke = Stroke::new(1.0, p.curve_axis);
    painter.line_segment([Pos2::new(plot.left(), plot.top()), Pos2::new(plot.left(), plot.bottom())], axis_stroke);
    painter.line_segment([Pos2::new(plot.left(), plot.bottom()), Pos2::new(plot.right(), plot.bottom())], axis_stroke);

    let pts: Vec<Pos2> = fan
        .CurvePoints
        .iter()
        .map(|pt| Pos2::new(map_x(pt.Temp as f32), map_y(pt.Percent as f32)))
        .collect();

    // Fill under curve
    if pts.len() >= 2 {
        let mut mesh = egui::epaint::Mesh::default();
        let color = p.curve_fill;
        for i in 0..pts.len() - 1 {
            let a = pts[i];
            let b = pts[i + 1];
            let base = mesh.vertices.len() as u32;
            let v = |pos: Pos2| egui::epaint::Vertex {
                pos,
                uv: egui::epaint::WHITE_UV,
                color,
            };
            mesh.vertices.push(v(Pos2::new(a.x, plot.bottom())));
            mesh.vertices.push(v(a));
            mesh.vertices.push(v(b));
            mesh.vertices.push(v(Pos2::new(b.x, plot.bottom())));
            mesh.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        painter.add(Shape::mesh(mesh));
    }

    // Lines
    let accent_stroke = Stroke::new(2.0, p.accent);
    for i in 0..pts.len().saturating_sub(1) {
        painter.line_segment([pts[i], pts[i + 1]], accent_stroke);
    }
    for pt in &pts {
        painter.circle_filled(*pt, 1.0, p.accent);
    }

    // Live temperature marker
    if let Some(t) = live_temp {
        let x = map_x(t);
        let mut y = plot.top();
        while y < plot.bottom() {
            let y2 = (y + 3.5).min(plot.bottom());
            painter.line_segment([Pos2::new(x, y), Pos2::new(x, y2)], Stroke::new(1.0, p.accent));
            y += 7.0;
        }
        let pct = curve::evaluate(&fan.CurvePoints, t);
        let dot = Pos2::new(x, map_y(pct));
        painter.circle_filled(dot, 4.5, p.accent);
    }

    // Nodes
    for (i, pt) in pts.iter().enumerate() {
        let active = state.drag == Some(i) || state.hover == Some(i);
        if active {
            painter.circle_filled(*pt, 6.0, p.accent);
        } else {
            painter.circle_filled(*pt, 5.0, p.surface_alt);
            painter.circle_stroke(*pt, 5.0, Stroke::new(2.0, p.accent));
        }
    }
}

// ======================= Icons =======================

fn draw_sun(painter: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.3, color);
    painter.circle_stroke(c, 3.2, stroke);
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::FRAC_PI_4;
        let (s, co) = a.sin_cos();
        painter.line_segment(
            [Pos2::new(c.x + co * 5.2, c.y + s * 5.2), Pos2::new(c.x + co * 7.0, c.y + s * 7.0)],
            stroke,
        );
    }
}

fn draw_moon(painter: &egui::Painter, c: Pos2, color: Color32, bg: Color32) {
    painter.circle_filled(c, 5.6, color);
    painter.circle_filled(Pos2::new(c.x + 2.6, c.y - 1.8), 4.8, bg);
}

fn draw_icon_monitor(painter: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    let r = Rect::from_min_max(Pos2::new(c.x - 7.5, c.y - 6.5), Pos2::new(c.x + 7.5, c.y + 4.0));
    painter.rect_stroke(r, CornerRadius::same(2), stroke, StrokeKind::Inside);
    painter.line_segment([Pos2::new(c.x, c.y + 4.0), Pos2::new(c.x, c.y + 7.0)], stroke);
    painter.line_segment([Pos2::new(c.x - 4.5, c.y + 7.0), Pos2::new(c.x + 4.5, c.y + 7.0)], stroke);
}

fn draw_icon_fan(painter: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    painter.circle_stroke(c, 7.0, stroke);
    painter.circle_filled(c, 1.8, color);
    for i in 0..4 {
        let a = i as f32 * std::f32::consts::FRAC_PI_2 + 0.6;
        let (s, co) = a.sin_cos();
        painter.line_segment(
            [Pos2::new(c.x + co * 2.2, c.y + s * 2.2), Pos2::new(c.x + co * 6.0, c.y + s * 6.0)],
            Stroke::new(1.3, color),
        );
    }
}

fn draw_icon_chip(painter: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    let r = Rect::from_center_size(c, Vec2::splat(12.0));
    painter.rect_stroke(r, CornerRadius::same(2), stroke, StrokeKind::Inside);
    let inner = Rect::from_center_size(c, Vec2::splat(5.0));
    painter.rect_stroke(inner, CornerRadius::same(1), stroke, StrokeKind::Inside);
    for d in [-4.0f32, 0.0, 4.0] {
        painter.line_segment([Pos2::new(c.x + d, c.y - 6.0), Pos2::new(c.x + d, c.y - 8.0)], stroke);
        painter.line_segment([Pos2::new(c.x + d, c.y + 6.0), Pos2::new(c.x + d, c.y + 8.0)], stroke);
        painter.line_segment([Pos2::new(c.x - 6.0, c.y + d), Pos2::new(c.x - 8.0, c.y + d)], stroke);
        painter.line_segment([Pos2::new(c.x + 6.0, c.y + d), Pos2::new(c.x + 8.0, c.y + d)], stroke);
    }
}

fn draw_icon_dev(painter: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    let r = Rect::from_center_size(c, Vec2::new(15.0, 12.0));
    painter.rect_stroke(r, CornerRadius::same(2), stroke, StrokeKind::Inside);
    painter.line_segment(
        [Pos2::new(c.x - 4.5, c.y - 3.0), Pos2::new(c.x - 1.0, c.y)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(c.x - 4.5, c.y + 3.0), Pos2::new(c.x - 1.0, c.y)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(c.x + 1.0, c.y + 3.0), Pos2::new(c.x + 5.0, c.y + 3.0)],
        stroke,
    );
}

fn draw_icon_specs(painter: &egui::Painter, c: Pos2, color: Color32) {
    let r = Rect::from_center_size(c, Vec2::new(16.0, 15.0));
    painter.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.5, color), StrokeKind::Inside);
    for i in 0..3 {
        let y = r.top() + 4.0 + i as f32 * 3.6;
        let line = Rect::from_min_max(
            Pos2::new(r.left() + 3.5, y),
            Pos2::new(r.right() - 3.5 - if i == 2 { 3.0 } else { 0.0 }, y + 1.4),
        );
        painter.rect_filled(line, 0, color);
    }
}

fn draw_icon_gpu(painter: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    let r = Rect::from_center_size(Pos2::new(c.x, c.y - 1.5), Vec2::new(17.0, 11.0));
    painter.rect_stroke(r, CornerRadius::same(2), stroke, StrokeKind::Inside);
    painter.circle_stroke(Pos2::new(c.x - 2.5, c.y - 1.5), 3.4, Stroke::new(1.2, color));
    painter.circle_filled(Pos2::new(c.x - 2.5, c.y - 1.5), 1.0, color);
    painter.line_segment(
        [
            Pos2::new(r.right() - 2.6, r.top()),
            Pos2::new(r.right() - 2.6, r.bottom()),
        ],
        Stroke::new(1.0, color),
    );
    painter.line_segment(
        [
            Pos2::new(c.x - 4.5, r.bottom() + 2.2),
            Pos2::new(c.x + 4.5, r.bottom() + 2.2),
        ],
        Stroke::new(1.4, color),
    );
}

fn draw_icon_disk(painter: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    let r = Rect::from_center_size(Pos2::new(c.x, c.y - 1.0), Vec2::new(16.0, 12.0));
    painter.rect_stroke(r, CornerRadius::same(2), stroke, StrokeKind::Inside);
    let line = Rect::from_min_max(
        Pos2::new(r.left(), r.top() + 6.0),
        Pos2::new(r.right(), r.top() + 6.8),
    );
    painter.rect_filled(line, 0, color);
    painter.circle_filled(Pos2::new(r.right() - 3.0, r.bottom() - 2.4), 1.0, color);
    painter.line_segment(
        [Pos2::new(c.x - 4.0, r.bottom() + 2.5), Pos2::new(c.x + 4.0, r.bottom() + 2.5)],
        Stroke::new(1.4, color),
    );
}

fn draw_icon_uninstall(painter: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    let lid_y = c.y - 5.6;
    painter.line_segment(
        [Pos2::new(c.x - 6.5, lid_y), Pos2::new(c.x + 6.5, lid_y)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(c.x - 2.2, lid_y), Pos2::new(c.x - 2.2, lid_y - 2.4)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(c.x + 2.2, lid_y), Pos2::new(c.x + 2.2, lid_y - 2.4)],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(c.x - 2.2, lid_y - 2.4),
            Pos2::new(c.x + 2.2, lid_y - 2.4),
        ],
        stroke,
    );
    let body = Rect::from_min_max(
        Pos2::new(c.x - 4.8, lid_y + 1.4),
        Pos2::new(c.x + 4.8, c.y + 7.2),
    );
    painter.rect_stroke(body, CornerRadius::same(1), stroke, StrokeKind::Inside);
    painter.line_segment(
        [Pos2::new(c.x - 1.6, body.top() + 2.2), Pos2::new(c.x - 1.6, body.bottom() - 2.2)],
        Stroke::new(1.1, color),
    );
    painter.line_segment(
        [Pos2::new(c.x + 1.6, body.top() + 2.2), Pos2::new(c.x + 1.6, body.bottom() - 2.2)],
        Stroke::new(1.1, color),
    );
}

fn draw_icon_store(painter: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    let body = Rect::from_min_max(
        Pos2::new(c.x - 6.2, c.y - 3.2),
        Pos2::new(c.x + 6.2, c.y + 7.2),
    );
    painter.rect_stroke(body, CornerRadius::same(2), stroke, StrokeKind::Inside);
    painter.line_segment(
        [Pos2::new(c.x - 2.8, c.y - 3.2), Pos2::new(c.x - 2.8, c.y - 5.2)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(c.x + 2.8, c.y - 3.2), Pos2::new(c.x + 2.8, c.y - 5.2)],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(c.x - 2.8, c.y - 5.2),
            Pos2::new(c.x + 2.8, c.y - 5.2),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(c.x - 2.2, c.y + 1.2),
            Pos2::new(c.x - 2.2, c.y + 4.2),
        ],
        Stroke::new(1.0, color),
    );
    painter.line_segment(
        [
            Pos2::new(c.x + 2.2, c.y + 1.2),
            Pos2::new(c.x + 2.2, c.y + 4.2),
        ],
        Stroke::new(1.0, color),
    );
}

fn draw_icon_gauge(painter: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    let r = 7.2f32;
    let start = std::f32::consts::PI * 0.75;
    let end = std::f32::consts::PI * 2.25;
    let mut pts = Vec::new();
    for i in 0..=24 {
        let a = start + (end - start) * i as f32 / 24.0;
        pts.push(Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r));
    }
    painter.add(Shape::line(pts, stroke));
    let na = std::f32::consts::PI * 1.72;
    painter.line_segment(
        [
            c,
            Pos2::new(c.x + na.cos() * 4.8, c.y + na.sin() * 4.8),
        ],
        Stroke::new(1.5, color),
    );
    painter.circle_filled(c, 1.6, color);
}

fn draw_icon_gear(painter: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    painter.circle_stroke(c, 5.0, stroke);
    painter.circle_stroke(c, 1.8, stroke);
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::FRAC_PI_4;
        let (s, co) = a.sin_cos();
        painter.line_segment(
            [Pos2::new(c.x + co * 5.6, c.y + s * 5.6), Pos2::new(c.x + co * 7.6, c.y + s * 7.6)],
            Stroke::new(1.6, color),
        );
    }
}

fn draw_icon_power(painter: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    let r = 6.2f32;
    let half_pi = std::f32::consts::FRAC_PI_2;
    let start = -half_pi + 0.65;
    let end = half_pi * 3.0 - 0.65;
    let mut pts = Vec::new();
    for i in 0..=28 {
        let a = start + (end - start) * i as f32 / 28.0;
        pts.push(Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r));
    }
    painter.add(Shape::line(pts, stroke));
    painter.line_segment(
        [Pos2::new(c.x, c.y - 7.4), Pos2::new(c.x, c.y - 2.0)],
        Stroke::new(1.6, color),
    );
}

fn draw_icon_clean(painter: &egui::Painter, c: Pos2, color: Color32) {
    let sparkle = |cx: f32, cy: f32, r: f32, stroke: Stroke| {
        let k = r * 0.30;
        painter.add(Shape::line(
            vec![
                Pos2::new(cx, cy - r),
                Pos2::new(cx + k, cy - k),
                Pos2::new(cx + r, cy),
                Pos2::new(cx + k, cy + k),
                Pos2::new(cx, cy + r),
                Pos2::new(cx - k, cy + k),
                Pos2::new(cx - r, cy),
                Pos2::new(cx - k, cy - k),
                Pos2::new(cx, cy - r),
            ],
            stroke,
        ));
    };
    sparkle(c.x - 1.4, c.y + 1.6, 6.4, Stroke::new(1.4, color));
    sparkle(c.x + 5.0, c.y - 4.8, 3.0, Stroke::new(1.2, color));
}

fn draw_reset(painter: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    let r = 5.0f32;
    let start = -0.9f32; // radians (screen coords, clockwise positive)
    let end = start + std::f32::consts::PI * 1.55;
    let mut points = Vec::new();
    let steps = 20;
    for i in 0..=steps {
        let a = start + (end - start) * i as f32 / steps as f32;
        points.push(Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r));
    }
    painter.add(Shape::line(points, stroke));
    // Arrow head at the start point
    let a = start;
    let tip = Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r);
    let tangent = -a + std::f32::consts::FRAC_PI_2; // direction into arc
    let dir = Vec2::new(tangent.cos(), tangent.sin()) * -1.0;
    let perp = Vec2::new(-dir.y, dir.x);
    painter.line_segment([tip, tip - dir * 3.6 + perp * 3.0], stroke);
    painter.line_segment([tip, tip - dir * 3.6 - perp * 3.0], stroke);
}
