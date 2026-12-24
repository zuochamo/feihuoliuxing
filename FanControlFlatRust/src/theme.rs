use eframe::egui::Color32;

#[derive(Clone, Copy, PartialEq)]
pub struct Palette {
    pub bg: Color32,
    pub sidebar: Color32,
    pub surface: Color32,
    pub surface_alt: Color32,
    pub surface_hover: Color32,
    pub border_soft: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_pressed: Color32,
    pub accent_soft: Color32,
    pub success: Color32,
    pub warn: Color32,
    pub danger: Color32,
    pub warn_soft: Color32,
    pub track: Color32,
    pub scroll_thumb: Color32,
    pub selection: Color32,
    pub window_btn_hover: Color32,
    pub close_hover: Color32,
    pub curve_fill: Color32,
    pub curve_grid: Color32,
    pub curve_axis: Color32,
    pub is_dark: bool,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const fn rgba(hex: u32) -> Color32 {
    Color32::from_rgba_premultiplied(
        ((hex >> 16) & 0xFF) as u8,
        ((hex >> 8) & 0xFF) as u8,
        (hex & 0xFF) as u8,
        (hex >> 24) as u8,
    )
}

pub fn dark() -> Palette {
    Palette {
        bg: rgb(0x0E1116),
        sidebar: rgb(0x111419),
        surface: rgb(0x151920),
        surface_alt: rgb(0x1A1F28),
        surface_hover: rgb(0x1E242F),
        border_soft: rgb(0x212733),
        border_strong: rgb(0x2D3543),
        text: rgb(0xE8ECF3),
        text_secondary: rgb(0x8C97A8),
        text_muted: rgb(0x5C6677),
        accent: rgb(0x3D8BFF),
        accent_hover: rgb(0x5B9DFF),
        accent_pressed: rgb(0x2D73DD),
        accent_soft: rgb(0x1B2A45),
        success: rgb(0x2FBF71),
        warn: rgb(0xF0A93B),
        danger: rgb(0xEF5B5B),
        warn_soft: rgb(0x2B2113),
        track: rgb(0x262D39),
        scroll_thumb: rgb(0x2D3543),
        selection: rgb(0x1D2A42),
        window_btn_hover: rgb(0x1E242F),
        close_hover: rgb(0xD94040),
        curve_fill: Color32::from_rgba_unmultiplied(0x3D, 0x8B, 0xFF, 0x2A),
        curve_grid: rgb(0x1F2530),
        curve_axis: rgb(0x2B3341),
        is_dark: true,
    }
}

pub fn light() -> Palette {
    Palette {
        bg: rgb(0xEEF1F5),
        sidebar: rgb(0xF8F9FB),
        surface: rgb(0xFFFFFF),
        surface_alt: rgb(0xF4F6F9),
        surface_hover: rgb(0xEEF1F6),
        border_soft: rgb(0xE2E7EF),
        border_strong: rgb(0xCBD3DF),
        text: rgb(0x18202C),
        text_secondary: rgb(0x5E6A7B),
        text_muted: rgb(0x8B95A5),
        accent: rgb(0x2563EB),
        accent_hover: rgb(0x3B76F0),
        accent_pressed: rgb(0x1B4FC4),
        accent_soft: rgb(0xE4EDFC),
        success: rgb(0x1E9E5A),
        warn: rgb(0xC27A12),
        danger: rgb(0xD64545),
        warn_soft: rgb(0xFFF3DF),
        track: rgb(0xE2E7EF),
        scroll_thumb: rgb(0xC5CDD9),
        selection: rgb(0xE6EEFC),
        window_btn_hover: rgb(0xE7EBF1),
        close_hover: rgb(0xE04343),
        curve_fill: Color32::from_rgba_unmultiplied(0x25, 0x63, 0xEB, 0x2A),
        curve_grid: rgb(0xECF0F5),
        curve_axis: rgb(0xD5DCE6),
        is_dark: false,
    }
}

impl Palette {
    pub fn for_theme(is_dark: bool) -> Self {
        if is_dark { dark() } else { light() }
    }

    pub fn glass(base: &Palette, opacity: f32, wall_avg: f32) -> Self {
        let o = opacity.clamp(0.40, 1.0);
        if !base.is_dark {
            // 浅色主题：根据壁纸平均亮度只补足保证深色文字可读所需的最低白底，
            // 避免对深色壁纸叠加高不透明度白色导致整张壁纸被洗白；
            // 滑块拉到 100% 时所有面板仍然完全不透明。
            let lum = wall_avg.clamp(0.0, 1.0);
            let min_bg = ((0.42 - lum) / (1.0 - lum).max(0.08)).clamp(0.04, 0.60);
            let t = ((o - 0.40) / 0.60).clamp(0.0, 1.0);
            let bg_a = (min_bg + (1.0 - min_bg) * t.powf(2.0)).min(1.0);
            let min_sidebar = (0.28 + min_bg * 0.35).min(0.65);
            let sidebar_a = (min_sidebar + (1.0 - min_sidebar) * t.powf(1.5)).min(1.0);
            let min_surface = 0.46;
            let surface_a = (min_surface + (1.0 - min_surface) * t.powf(1.5)).min(1.0);
            let alt_a = (surface_a + 0.05).min(1.0);
            let hover_a = (surface_a + 0.10).min(1.0);
            let soft_a = (0.45 + 0.55 * o.powf(1.4)).min(1.0);
            let border_a = (0.35 + 0.50 * o).min(1.0);
            return Palette {
                bg: with_alpha(base.bg, bg_a),
                sidebar: with_alpha(base.sidebar, sidebar_a),
                surface: with_alpha(base.surface, surface_a),
                surface_alt: with_alpha(base.surface_alt, alt_a),
                surface_hover: with_alpha(base.surface_hover, hover_a),
                border_soft: with_alpha(base.border_soft, border_a),
                border_strong: with_alpha(base.border_strong, (border_a + 0.10).min(1.0)),
                text: base.text,
                text_secondary: rgb(0x344152),
                text_muted: rgb(0x4E5B6D),
                accent: base.accent,
                accent_hover: base.accent_hover,
                accent_pressed: base.accent_pressed,
                accent_soft: with_alpha(base.accent_soft, soft_a),
                success: base.success,
                warn: base.warn,
                danger: base.danger,
                warn_soft: with_alpha(base.warn_soft, soft_a),
                track: with_alpha(base.track, soft_a),
                scroll_thumb: with_alpha(base.scroll_thumb, (0.50 + 0.50 * o.powf(1.4)).min(1.0)),
                selection: with_alpha(base.selection, soft_a),
                window_btn_hover: with_alpha(base.window_btn_hover, (0.40 + 0.60 * o.powf(1.4)).min(1.0)),
                close_hover: base.close_hover,
                curve_fill: base.curve_fill,
                curve_grid: with_alpha(base.curve_grid, 0.25 + o * 0.35),
                curve_axis: with_alpha(base.curve_axis, 0.35 + o * 0.40),
                is_dark: false,
            };
        }
        let up = |extra: f32| (o + extra).min(1.0);
        let border = |extra: f32| (extra + o * 0.55).min(1.0);
        let (ts, tm) = (rgb(0xB4BECD), rgb(0x8C98AA));
        Palette {
            bg: with_alpha(base.bg, up(0.08)),
            sidebar: with_alpha(base.sidebar, up(0.16)),
            surface: with_alpha(base.surface, up(0.22)),
            surface_alt: with_alpha(base.surface_alt, up(0.26)),
            surface_hover: with_alpha(base.surface_hover, up(0.30)),
            border_soft: with_alpha(base.border_soft, border(0.30)),
            border_strong: with_alpha(base.border_strong, border(0.40)),
            text: base.text,
            text_secondary: ts,
            text_muted: tm,
            accent: base.accent,
            accent_hover: base.accent_hover,
            accent_pressed: base.accent_pressed,
            accent_soft: with_alpha(base.accent_soft, up(0.12)),
            success: base.success,
            warn: base.warn,
            danger: base.danger,
            warn_soft: with_alpha(base.warn_soft, up(0.12)),
            track: with_alpha(base.track, up(0.12)),
            scroll_thumb: with_alpha(base.scroll_thumb, up(0.18)),
            selection: with_alpha(base.selection, up(0.14)),
            window_btn_hover: with_alpha(base.window_btn_hover, up(0.22)),
            close_hover: base.close_hover,
            curve_fill: base.curve_fill,
            curve_grid: with_alpha(base.curve_grid, 0.25 + o * 0.35),
            curve_axis: with_alpha(base.curve_axis, 0.35 + o * 0.40),
            is_dark: base.is_dark,
        }
    }
}

fn with_alpha(c: Color32, a: f32) -> Color32 {
    let a = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub fn apply_visuals(ctx: &eframe::egui::Context, p: &Palette) {
    let mut visuals = if p.is_dark {
        eframe::egui::Visuals::dark()
    } else {
        eframe::egui::Visuals::light()
    };
    visuals.panel_fill = p.bg;
    visuals.window_fill = p.surface;
    visuals.extreme_bg_color = p.surface_alt;
    visuals.faint_bg_color = p.surface_alt;
    visuals.code_bg_color = p.surface_alt;
    visuals.window_stroke = eframe::egui::Stroke::new(1.0_f32, p.border_soft);
    visuals.override_text_color = Some(p.text);
    visuals.selection.bg_fill = p.selection;
    visuals.selection.stroke = eframe::egui::Stroke::new(1.0, p.accent);
    visuals.hyperlink_color = p.accent;
    visuals.widgets.noninteractive.bg_fill = p.surface;
    visuals.widgets.noninteractive.weak_bg_fill = p.surface;
    visuals.widgets.noninteractive.bg_stroke = eframe::egui::Stroke::new(1.0, p.border_soft);
    visuals.widgets.noninteractive.fg_stroke = eframe::egui::Stroke::new(1.0, p.text);
    visuals.widgets.inactive.bg_fill = p.scroll_thumb;
    visuals.widgets.inactive.weak_bg_fill = p.surface_alt;
    visuals.widgets.inactive.bg_stroke = eframe::egui::Stroke::new(1.0, p.border_soft);
    visuals.widgets.inactive.fg_stroke = eframe::egui::Stroke::new(1.0, p.text);
    visuals.widgets.hovered.bg_fill = p.border_strong;
    visuals.widgets.hovered.weak_bg_fill = p.surface_hover;
    visuals.widgets.hovered.bg_stroke = eframe::egui::Stroke::new(1.0, p.accent);
    visuals.widgets.hovered.fg_stroke = eframe::egui::Stroke::new(1.0, p.text);
    visuals.widgets.active.bg_fill = p.accent;
    visuals.widgets.active.weak_bg_fill = p.selection;
    visuals.widgets.active.bg_stroke = eframe::egui::Stroke::new(1.0, p.accent);
    visuals.widgets.active.fg_stroke = eframe::egui::Stroke::new(1.0, p.accent);
    visuals.widgets.open.bg_fill = p.surface_alt;
    visuals.widgets.open.weak_bg_fill = p.surface_alt;
    visuals.widgets.open.bg_stroke = eframe::egui::Stroke::new(1.0, p.border_strong);
    visuals.window_corner_radius = eframe::egui::CornerRadius::same(4);
    visuals.menu_corner_radius = eframe::egui::CornerRadius::same(4);

    let theme = if p.is_dark {
        eframe::egui::Theme::Dark
    } else {
        eframe::egui::Theme::Light
    };
    ctx.set_theme(if p.is_dark {
        eframe::egui::ThemePreference::Dark
    } else {
        eframe::egui::ThemePreference::Light
    });
    ctx.set_visuals_of(theme, visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = eframe::egui::vec2(6.0, 6.0);
    style.spacing.window_margin = eframe::egui::Margin::same(6);
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.floating = false;
    style.spacing.scroll.foreground_color = false;
    style.spacing.interact_size.y = 24.0;
    ctx.set_style(style);
}
