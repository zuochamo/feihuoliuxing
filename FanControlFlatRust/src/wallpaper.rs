#![allow(non_snake_case)]

use eframe::egui::{ColorImage, Pos2, Rect, Vec2};
use std::ffi::c_void;

pub const BUILTINS: &[(&str, &str)] = &[
    ("aurora", "极光"),
    ("dusk", "暮光"),
    ("ocean", "深海"),
    ("ember", "熔岩"),
    ("glacier", "冰川"),
];

const DISPLAY_W: usize = 320;
const DISPLAY_H: usize = 200;
const PREVIEW_W: usize = 160;
const PREVIEW_H: usize = 100;
const CUSTOM_MAX_SIDE: u32 = 2560;

pub fn is_builtin(id: &str) -> bool {
    BUILTINS.iter().any(|(k, _)| *k == id)
}

pub fn builtin_display(id: &str) -> ColorImage {
    let mut px = render_raw(id, DISPLAY_W, DISPLAY_H);
    box_blur_rgba(&mut px, DISPLAY_W, DISPLAY_H, 2, 2);
    ColorImage::from_rgba_unmultiplied([DISPLAY_W, DISPLAY_H], &px)
}

pub fn builtin_preview(id: &str) -> ColorImage {
    let mut px = render_raw(id, PREVIEW_W, PREVIEW_H);
    box_blur_rgba(&mut px, PREVIEW_W, PREVIEW_H, 1, 1);
    ColorImage::from_rgba_unmultiplied([PREVIEW_W, PREVIEW_H], &px)
}

pub fn custom_image(path: &str) -> Result<(ColorImage, ColorImage), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("无法读取图片：{}", e))?;
    let img = image::load_from_memory(&bytes)
        .map_err(|_| "无法解析图片（支持 PNG / JPG / BMP 格式）".to_string())?;
    let rgba = img.to_rgba8();
    let (iw, ih) = rgba.dimensions();
    if iw == 0 || ih == 0 {
        return Err("图片尺寸无效".to_string());
    }
    let (dw, dh) = fit_dims(iw, ih, CUSTOM_MAX_SIDE);
    let display = if dw == iw && dh == ih {
        rgba
    } else {
        image::imageops::resize(&rgba, dw, dh, image::imageops::FilterType::Lanczos3)
    };
    let preview = cover_resize(&display, PREVIEW_W, PREVIEW_H);
    let disp_px = display.into_raw();
    let prev_px = preview.into_raw();
    Ok((
        ColorImage::from_rgba_unmultiplied([dw as usize, dh as usize], &disp_px),
        ColorImage::from_rgba_unmultiplied([PREVIEW_W, PREVIEW_H], &prev_px),
    ))
}

fn fit_dims(iw: u32, ih: u32, max_side: u32) -> (u32, u32) {
    let m = iw.max(ih);
    if m <= max_side || m == 0 {
        return (iw, ih);
    }
    let scale = max_side as f32 / m as f32;
    (
        (iw as f32 * scale).round().max(1.0) as u32,
        (ih as f32 * scale).round().max(1.0) as u32,
    )
}

fn cover_resize(src: &image::RgbaImage, tw: usize, th: usize) -> image::RgbaImage {
    let (iw, ih) = src.dimensions();
    let target_ar = tw as f32 / th as f32;
    let src_ar = iw as f32 / ih as f32;
    let (cw, ch) = if src_ar > target_ar {
        (((ih as f32) * target_ar).round().max(1.0) as u32, ih)
    } else {
        (iw, ((iw as f32) / target_ar).round().max(1.0) as u32)
    };
    let cw = cw.min(iw);
    let ch = ch.min(ih);
    let x0 = (iw - cw) / 2;
    let y0 = (ih - ch) / 2;
    let cropped = image::imageops::crop_imm(src, x0, y0, cw, ch).to_image();
    image::imageops::resize(&cropped, tw as u32, th as u32, image::imageops::FilterType::Lanczos3)
}

fn box_blur_rgba(px: &mut [u8], w: usize, h: usize, r: usize, passes: usize) {
    if r == 0 || w == 0 || h == 0 {
        return;
    }
    let r = r as isize;
    let mut tmp = vec![0u8; px.len()];
    for _ in 0..passes {
        for y in 0..h {
            let row = y * w;
            for x in 0..w {
                let x0 = (x as isize - r).max(0) as usize;
                let x1 = (x as isize + r).min(w as isize - 1) as usize;
                let n = (x1 - x0 + 1) as u32;
                let (mut sr, mut sg, mut sb, mut sa) = (0u32, 0u32, 0u32, 0u32);
                for k in x0..=x1 {
                    let i = (row + k) * 4;
                    sr += px[i] as u32;
                    sg += px[i + 1] as u32;
                    sb += px[i + 2] as u32;
                    sa += px[i + 3] as u32;
                }
                let o = (row + x) * 4;
                tmp[o] = (sr / n) as u8;
                tmp[o + 1] = (sg / n) as u8;
                tmp[o + 2] = (sb / n) as u8;
                tmp[o + 3] = (sa / n) as u8;
            }
        }
        for y in 0..h {
            let y0 = (y as isize - r).max(0) as usize;
            let y1 = (y as isize + r).min(h as isize - 1) as usize;
            let n = (y1 - y0 + 1) as u32;
            for x in 0..w {
                let (mut sr, mut sg, mut sb, mut sa) = (0u32, 0u32, 0u32, 0u32);
                for k in y0..=y1 {
                    let i = (k * w + x) * 4;
                    sr += tmp[i] as u32;
                    sg += tmp[i + 1] as u32;
                    sb += tmp[i + 2] as u32;
                    sa += tmp[i + 3] as u32;
                }
                let o = (y * w + x) * 4;
                px[o] = (sr / n) as u8;
                px[o + 1] = (sg / n) as u8;
                px[o + 2] = (sb / n) as u8;
                px[o + 3] = (sa / n) as u8;
            }
        }
    }
}

fn render_raw(id: &str, w: usize, h: usize) -> Vec<u8> {
    let mut px = vec![0u8; w * h * 4];
    for y in 0..h {
        let v = if h > 1 { y as f32 / (h - 1) as f32 } else { 0.0 };
        for x in 0..w {
            let u = if w > 1 { x as f32 / (w - 1) as f32 } else { 0.0 };
            let c = shade(id, u, v);
            let i = (y * w + x) * 4;
            px[i] = (c01(c[0]) * 255.0).round() as u8;
            px[i + 1] = (c01(c[1]) * 255.0).round() as u8;
            px[i + 2] = (c01(c[2]) * 255.0).round() as u8;
            px[i + 3] = 255;
        }
    }
    px
}

fn c01(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = c01(t);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn add(c: &mut [f32; 3], b: [f32; 3], k: f32) {
    c[0] += b[0] * k;
    c[1] += b[1] * k;
    c[2] += b[2] * k;
}

fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = c01((x - e0) / (e1 - e0));
    t * t * (3.0 - 2.0 * t)
}

fn shade(id: &str, u: f32, v: f32) -> [f32; 3] {
    match id {
        "dusk" => shade_dusk(u, v),
        "ocean" => shade_ocean(u, v),
        "ember" => shade_ember(u, v),
        "glacier" => shade_glacier(u, v),
        _ => shade_aurora(u, v),
    }
}

fn shade_aurora(u: f32, v: f32) -> [f32; 3] {
    let mut c = mix([0.015, 0.03, 0.09], [0.03, 0.10, 0.20], v);
    let star = ((u * 53.0).sin() * (v * 47.0).sin()).max(0.0).powi(24) * smooth(0.75, 0.15, v);
    add(&mut c, [0.8, 0.9, 1.0], star * 0.55);
    let hg = (-((v - 1.02) * 2.6).powi(2)).exp();
    add(&mut c, [0.05, 0.35, 0.32], hg * 0.35);
    for k in 0..4 {
        let kf = k as f32;
        let y0 = 0.24
            + kf * 0.09
            + 0.10 * (u * 3.4 + kf * 1.3).sin()
            + 0.045 * (u * 8.7 + kf * 2.1).sin();
        let wdt = 0.055 + 0.025 * (u * 5.0 + kf).sin();
        let d = ((v - y0) / wdt).abs();
        let inten = if d < 1.0 { (1.0 - d).powi(2) } else { 0.0 };
        let col = mix(
            [0.08, 0.92, 0.62],
            [0.36, 0.36, 0.98],
            c01(u * 1.15 - kf * 0.15),
        );
        let col = mix(col, [0.65, 0.30, 0.95], c01((0.45 - u) * 0.8));
        add(&mut c, col, inten * (0.34 + 0.06 * kf));
    }
    let rays = ((u * 31.0 + (u * 9.0).sin() * 2.2).sin() * 0.5 + 0.5).powi(3);
    let veil = rays * smooth(0.85, 0.20, v) * 0.16;
    add(&mut c, [0.15, 0.75, 0.60], veil);
    c
}

fn shade_dusk(u: f32, v: f32) -> [f32; 3] {
    let top = [0.09, 0.07, 0.24];
    let mid = [0.50, 0.18, 0.42];
    let bot = [0.98, 0.52, 0.26];
    let mut c = if v < 0.58 {
        mix(top, mid, smooth(0.0, 1.0, v / 0.58))
    } else {
        mix(mid, bot, smooth(0.0, 1.0, (v - 0.58) / 0.42))
    };
    let sx = 0.68f32;
    let sy = 0.70f32;
    let sd = ((u - sx).powi(2) + (v - sy).powi(2)).sqrt();
    add(&mut c, [1.0, 0.78, 0.45], (-(sd * sd) / 0.022).exp() * 0.75);
    if sd < 0.085 {
        c = mix(c, [1.0, 0.94, 0.74], smooth(0.085, 0.06, sd) * 0.92);
    }
    let cloud = ((u * 4.5 + v * 9.0 + (u * 2.0).sin() * 1.4).sin() * 0.5 + 0.5).powi(4);
    let mask = smooth(0.30, 0.62, v) * smooth(1.0, 0.75, v);
    c = mix(c, [0.16, 0.09, 0.22], cloud * mask * 0.45);
    add(
        &mut c,
        [1.0, 0.55, 0.30],
        (-((v - 0.62) * 4.0).powi(2)).exp() * 0.18,
    );
    c
}

fn shade_ocean(u: f32, v: f32) -> [f32; 3] {
    let mut c = mix([0.008, 0.035, 0.10], [0.015, 0.20, 0.28], v.powf(1.15));
    let beam = (-((u - 0.22 - v * 0.25) * 2.2).powi(2)).exp() * (1.0 - v * 0.55);
    add(&mut c, [0.12, 0.55, 0.65], beam * 0.42);
    let s1 = (u * 11.0 + v * 15.0 + (u * 4.0 + v * 3.0).sin() * 1.8).sin();
    let s2 = (u * 17.0 - v * 9.0 + (v * 5.0).sin() * 1.5).sin();
    let caustic = ((s1 * 0.5 + 0.5).powi(6) * 0.7 + (s2 * 0.5 + 0.5).powi(8) * 0.5)
        * (0.35 + 0.65 * v);
    add(&mut c, [0.14, 0.62, 0.68], caustic * 0.38);
    let shadow = ((u * 3.1 + 0.8).sin() * 0.5 + 0.5) * smooth(0.2, 1.0, v) * 0.16;
    c = mix(c, [0.01, 0.04, 0.10], shadow);
    c
}

fn shade_ember(u: f32, v: f32) -> [f32; 3] {
    let mut c = mix([0.055, 0.03, 0.035], [0.13, 0.045, 0.035], v);
    let d1 = ((u - 0.28).powi(2) + (v - 1.02).powi(2)).sqrt();
    add(&mut c, [1.0, 0.36, 0.08], (-(d1 * d1) / 0.15).exp() * 0.95);
    add(&mut c, [1.0, 0.68, 0.25], (-(d1 * d1) / 0.025).exp() * 0.55);
    let d2 = ((u - 0.80).powi(2) + (v - 0.82).powi(2)).sqrt();
    add(&mut c, [1.0, 0.52, 0.16], (-(d2 * d2) / 0.045).exp() * 0.45);
    let sw = (u * 4.2 + (v * 5.0 + 0.8).sin() * 1.7 + v * 2.5).sin() * 0.5 + 0.5;
    c = mix(c, [0.05, 0.025, 0.03], sw.powi(2) * smooth(0.85, 0.15, v) * 0.42);
    for i in 0..70u32 {
        let h1 = ((i as f32 * 12.9898 + 4.1).sin() * 43758.5453).fract().abs();
        let h2 = ((i as f32 * 78.233 + 1.7).sin() * 24634.6345).fract().abs();
        let px = h1;
        let py = 0.25 + h2 * 0.72;
        let dd = ((u - px).powi(2) + (v - py).powi(2) * 2.2).sqrt();
        if dd < 0.011 {
            let k = (1.0 - dd / 0.011).powi(2) * 0.9;
            add(&mut c, [1.0, 0.62, 0.22], k);
        }
    }
    c
}

fn shade_glacier(u: f32, v: f32) -> [f32; 3] {
    let mut c = mix([0.83, 0.93, 0.99], [0.10, 0.30, 0.50], smooth(0.0, 1.0, v.powf(0.85)));
    let dg = u * 0.85 + v * 0.55;
    let bands = ((dg * 7.0 + (dg * 2.3).sin() * 1.6).sin() * 0.5 + 0.5).powi(4);
    add(&mut c, [0.92, 0.98, 1.0], bands * 0.16);
    let r1 = 0.60 + 0.09 * (u * 6.3 + 0.4).sin() + 0.05 * (u * 15.0 + 1.2).sin();
    let far = smooth(r1 - 0.012, r1 + 0.012, v);
    c = mix(c, [0.26, 0.44, 0.62], far * 0.85);
    let r2 = 0.74 + 0.08 * (u * 4.1 + 2.1).sin() + 0.04 * (u * 11.0 + 0.3).sin();
    let near = smooth(r2 - 0.012, r2 + 0.012, v);
    c = mix(c, [0.09, 0.20, 0.36], near * 0.92);
    let cap = smooth(r1 - 0.02, r1, v)
        * smooth(r1 + 0.05, r1 + 0.01, v)
        * (0.5 + 0.5 * (u * 23.0).sin());
    add(&mut c, [0.9, 0.97, 1.0], cap * 0.25);
    let g = ((u - 0.20).powi(2) + (v + 0.05).powi(2)).sqrt();
    add(&mut c, [0.65, 0.88, 1.0], (-(g * g) / 0.10).exp() * 0.35);
    c
}

pub fn luminance_stats(img: &ColorImage) -> (f32, f32, f32) {
    let mut hist = [0u32; 256];
    let mut sum = 0f64;
    for c in &img.pixels {
        let l = (0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32) / 255.0;
        let l = l.clamp(0.0, 1.0);
        sum += l as f64;
        hist[(l * 255.0).round() as usize] += 1;
    }
    let n = img.pixels.len().max(1);
    let avg = (sum / n as f64) as f32;
    let pct = |p: f32| -> f32 {
        let target = ((n as f32) * p).ceil() as u32;
        let mut acc = 0u32;
        for (i, &h) in hist.iter().enumerate() {
            acc += h;
            if acc >= target {
                return i as f32 / 255.0;
            }
        }
        1.0
    };
    (avg, pct(0.95), pct(0.05))
}

pub fn cover_uv(tex: Vec2, area: Vec2) -> Rect {
    let full = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    if tex.x <= 0.0 || tex.y <= 0.0 || area.x <= 0.0 || area.y <= 0.0 {
        return full;
    }
    let ta = tex.x / tex.y;
    let aa = area.x / area.y;
    if aa > ta {
        let h = ta / aa;
        let v0 = (1.0 - h) * 0.5;
        Rect::from_min_max(Pos2::new(0.0, v0), Pos2::new(1.0, v0 + h))
    } else {
        let w = aa / ta;
        let u0 = (1.0 - w) * 0.5;
        Rect::from_min_max(Pos2::new(u0, 0.0), Pos2::new(u0 + w, 1.0))
    }
}

#[cfg(windows)]
#[repr(C)]
struct OpenFileNameW {
    lStructSize: u32,
    hwndOwner: *mut c_void,
    hInstance: *mut c_void,
    lpstrFilter: *const u16,
    lpstrCustomFilter: *mut u16,
    nMaxCustFilter: u32,
    nFilterIndex: u32,
    lpstrFile: *mut u16,
    nMaxFile: u32,
    lpstrFileTitle: *mut u16,
    nMaxFileTitle: u32,
    lpstrInitialDir: *const u16,
    lpstrTitle: *const u16,
    Flags: u32,
    nFileOffset: u16,
    nFileExtension: u16,
    lpstrDefExt: *const u16,
    lCustData: isize,
    lpfnHook: *const c_void,
    lpTemplateName: *const u16,
    pvReserved: *mut c_void,
    dwReserved: u32,
    FlagsEx: u32,
}

#[cfg(windows)]
#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(ofn: *mut OpenFileNameW) -> i32;
}

#[cfg(windows)]
#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
}

#[cfg(windows)]
pub fn pick_image() -> Option<String> {
    unsafe {
        CoInitializeEx(std::ptr::null_mut(), 0x2);
        let filter: Vec<u16> = "图片文件 (*.png;*.jpg;*.jpeg;*.bmp)\0*.png;*.jpg;*.jpeg;*.bmp\0所有文件 (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
        let title = crate::win::wide("选择壁纸图片");
        let def_ext = crate::win::wide("png");
        let mut file_buf = [0u16; 1024];
        let mut ofn = OpenFileNameW {
            lStructSize: std::mem::size_of::<OpenFileNameW>() as u32,
            hwndOwner: std::ptr::null_mut(),
            hInstance: std::ptr::null_mut(),
            lpstrFilter: filter.as_ptr(),
            lpstrCustomFilter: std::ptr::null_mut(),
            nMaxCustFilter: 0,
            nFilterIndex: 1,
            lpstrFile: file_buf.as_mut_ptr(),
            nMaxFile: file_buf.len() as u32,
            lpstrFileTitle: std::ptr::null_mut(),
            nMaxFileTitle: 0,
            lpstrInitialDir: std::ptr::null(),
            lpstrTitle: title.as_ptr(),
            Flags: 0x0008_0000 | 0x0000_1000 | 0x0000_0800 | 0x0000_0004 | 0x0000_0008,
            nFileOffset: 0,
            nFileExtension: 0,
            lpstrDefExt: def_ext.as_ptr(),
            lCustData: 0,
            lpfnHook: std::ptr::null(),
            lpTemplateName: std::ptr::null(),
            pvReserved: std::ptr::null_mut(),
            dwReserved: 0,
            FlagsEx: 0,
        };
        if GetOpenFileNameW(&mut ofn) == 0 {
            return None;
        }
        let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
        let s = String::from_utf16_lossy(&file_buf[..end]);
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
}

#[cfg(not(windows))]
pub fn pick_image() -> Option<String> {
    // Linux 下优先使用 zenity / kdialog 的文件选择对话框。
    for (bin, args) in [
        ("zenity", vec!["--file-selection", "--title=选择壁纸图片", "--file-filter=图片文件 | *.png *.jpg *.jpeg *.bmp"]),
        ("kdialog", vec!["--getopenfilename", ".", "*.png *.jpg *.jpeg *.bmp"]),
    ] {
        if let Ok(out) = std::process::Command::new(bin).args(&args).output() {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
            return None;
        }
    }
    None
}
