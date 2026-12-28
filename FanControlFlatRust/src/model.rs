use serde::{Deserialize, Serialize};

pub const APP_VERSION: &str = env!("FHLX_APP_VERSION");
pub const APP_VERSION_TAG: &str = concat!("v", env!("FHLX_APP_VERSION"));
pub const MAX_TEMP_ID: &str = "__MAX__";
pub const DEFAULT_CURVE: [(u8, u8); 4] = [(30, 30), (50, 45), (70, 70), (85, 100)];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum FanMode {
    Default,
    Manual,
    Curve,
}

impl Default for FanMode {
    fn default() -> Self {
        FanMode::Default
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CurvePoint {
    pub Temp: f64,
    pub Percent: f64,
}

impl CurvePoint {
    pub fn new(temp: f64, percent: f64) -> Self {
        Self { Temp: temp, Percent: percent }
    }
}

pub fn default_curve() -> Vec<CurvePoint> {
    DEFAULT_CURVE
        .iter()
        .map(|&(t, p)| CurvePoint::new(t as f64, p as f64))
        .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FanConfig {
    pub Id: String,
    pub Name: String,
    pub Mode: FanMode,
    pub ManualPercent: f64,
    pub TempSource: String,
    pub CurvePoints: Vec<CurvePoint>,
}

impl Default for FanConfig {
    fn default() -> Self {
        Self {
            Id: String::new(),
            Name: String::new(),
            Mode: FanMode::Default,
            ManualPercent: 50.0,
            TempSource: MAX_TEMP_ID.to_string(),
            CurvePoints: default_curve(),
        }
    }
}

fn default_wallpaper() -> String {
    "none".to_string()
}

fn default_glass() -> f64 {
    62.0
}

fn default_minimize_to_tray() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppConfig {
    pub Theme: String,
    pub RefreshMs: u32,
    pub Fans: Vec<FanConfig>,
    #[serde(default = "default_wallpaper")]
    pub Wallpaper: String,
    #[serde(default)]
    pub WallpaperPath: String,
    #[serde(default = "default_glass")]
    pub GlassOpacity: f64,
    #[serde(default = "default_minimize_to_tray")]
    pub MinimizeToTray: bool,
    #[serde(default)]
    pub DeveloperMode: bool,
    #[serde(default)]
    pub UpdateSource: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            Theme: "Dark".to_string(),
            RefreshMs: 1000,
            Fans: Vec::new(),
            Wallpaper: default_wallpaper(),
            WallpaperPath: String::new(),
            GlassOpacity: default_glass(),
            MinimizeToTray: default_minimize_to_tray(),
            DeveloperMode: false,
            UpdateSource: String::new(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Reading {
    pub id: String,
    pub name: String,
    pub hardware_name: String,
    pub group: String,
    pub value: Option<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct ControlReading {
    pub id: String,
    pub name: String,
    pub hardware_name: String,
    pub output_percent: Option<f32>,
    pub warning: Option<String>,
    pub paired_rpm: Option<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct DeviceInfo {
    pub id: String,
    pub group: String,
    pub name: String,
    pub type_text: String,
    pub identifier: String,
    pub summary: Vec<(String, usize)>,
    pub key_readings: Vec<(String, String)>,
    pub extra_count: usize,
}

#[derive(Clone, Debug, Default)]
pub struct LiveCpu {
    pub core_speed_mhz: Option<f32>,
    pub multiplier: Option<f32>,
    pub bus_mhz: Option<f32>,
    pub voltage: Option<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub temps: Vec<Reading>,
    pub fans: Vec<Reading>,
    pub controls: Vec<ControlReading>,
    pub devices: Vec<DeviceInfo>,
    pub timestamp: String,
    pub update_ms: f64,
    pub error: Option<String>,
    pub live_cpu: Option<LiveCpu>,
}

#[derive(Clone, Debug, Default)]
pub struct InitStatus {
    pub elevated: bool,
    pub driver_error: Option<String>,
    pub nct_found: bool,
}

pub fn fmt_0_1(v: f32) -> String {
    let r = (v * 10.0).round() / 10.0;
    if (r - r.round()).abs() < 1e-4 {
        format!("{:.0}", r)
    } else {
        format!("{:.1}", r)
    }
}

pub fn fmt_0_2(v: f32) -> String {
    let r = (v * 100.0).round() / 100.0;
    if (r - r.round()).abs() < 1e-4 {
        format!("{:.0}", r)
    } else {
        let s = format!("{:.2}", r);
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}
