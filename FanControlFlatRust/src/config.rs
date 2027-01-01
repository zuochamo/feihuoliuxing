use crate::curve;
use crate::model::{AppConfig, FanConfig};
use std::path::PathBuf;

const DIR_NAME: &str = "飞火流星";
const LEGACY_DIR_NAME: &str = "FanControlFlat";

fn appdata_dir() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

pub fn config_dir() -> PathBuf {
    appdata_dir().join(DIR_NAME)
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

fn normalize(mut cfg: AppConfig) -> AppConfig {
    if cfg.Theme != "Dark" && cfg.Theme != "Light" {
        cfg.Theme = "Dark".to_string();
    }
    if !(250..=10000).contains(&cfg.RefreshMs) {
        cfg.RefreshMs = 1000;
    }
    let valid_wall = cfg.Wallpaper == "none"
        || cfg.Wallpaper == "custom"
        || crate::wallpaper::is_builtin(&cfg.Wallpaper);
    if !valid_wall {
        cfg.Wallpaper = "none".to_string();
    }
    if cfg.Wallpaper == "custom" && cfg.WallpaperPath.trim().is_empty() {
        cfg.Wallpaper = "none".to_string();
    }
    cfg.WallpaperPath = cfg.WallpaperPath.trim().to_string();
    if cfg.GlassOpacity.is_nan() {
        cfg.GlassOpacity = 62.0;
    }
    cfg.GlassOpacity = cfg.GlassOpacity.round().clamp(40.0, 100.0);
    for f in &mut cfg.Fans {
        normalize_fan(f);
    }
    cfg.UpdateSource = cfg.UpdateSource.trim().to_string();
    cfg
}

pub fn normalize_fan(f: &mut FanConfig) {
    if f.Name.trim().is_empty() {
        f.Name = "Fan".to_string();
    }
    if f.ManualPercent.is_nan() {
        f.ManualPercent = 0.0;
    }
    f.ManualPercent = f.ManualPercent.round().clamp(0.0, 100.0);
    if f.TempSource.trim().is_empty() {
        f.TempSource = crate::model::MAX_TEMP_ID.to_string();
    }
    f.CurvePoints = curve::normalize(&f.CurvePoints);
}

pub fn load() -> AppConfig {
    let path = config_path();
    let legacy = appdata_dir().join(LEGACY_DIR_NAME).join("config.json");
    let text = std::fs::read_to_string(&path).or_else(|_| -> std::io::Result<String> {
        let t = std::fs::read_to_string(&legacy)?;
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(&path, &t);
        }
        Ok(t)
    });
    match text {
        Ok(text) => match serde_json::from_str::<AppConfig>(&text) {
            Ok(cfg) => normalize(cfg),
            Err(_) => AppConfig::default(),
        },
        Err(_) => AppConfig::default(),
    }
}

pub fn save(cfg: &AppConfig) -> Result<(), String> {
    let dir = config_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    let path = config_path();
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}
