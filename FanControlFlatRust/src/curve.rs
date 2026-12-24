use crate::model::{default_curve, CurvePoint};
use std::cmp::Ordering;

fn clamp_pct(pct: f64) -> f64 {
    if pct <= 0.0 {
        0.0
    } else if pct >= 100.0 {
        100.0
    } else {
        pct
    }
}

pub fn evaluate(points: &[CurvePoint], temp: f32) -> f32 {
    if points.is_empty() {
        return 50.0;
    }
    let mut pts: Vec<&CurvePoint> = points.iter().collect();
    pts.sort_by(|a, b| a.Temp.partial_cmp(&b.Temp).unwrap_or(Ordering::Equal));

    let t = temp as f64;
    if t <= pts[0].Temp {
        return clamp_pct(pts[0].Percent) as f32;
    }
    let last = pts[pts.len() - 1];
    if t >= last.Temp {
        return clamp_pct(last.Percent) as f32;
    }
    for i in 0..pts.len() - 1 {
        let a = pts[i];
        let b = pts[i + 1];
        if t >= a.Temp && t <= b.Temp {
            let dt = b.Temp - a.Temp;
            if dt.abs() < 0.001 {
                return clamp_pct(b.Percent) as f32;
            }
            let factor = (t - a.Temp) / dt;
            return clamp_pct(a.Percent + (b.Percent - a.Percent) * factor) as f32;
        }
    }
    clamp_pct(last.Percent) as f32
}

pub fn normalize(points: &[CurvePoint]) -> Vec<CurvePoint> {
    if points.is_empty() {
        return default_curve();
    }
    let mut cleaned: Vec<CurvePoint> = points
        .iter()
        .map(|p| CurvePoint::new(p.Temp.round().clamp(0.0, 100.0), p.Percent.round().clamp(0.0, 100.0)))
        .collect();
    cleaned.sort_by(|a, b| a.Temp.partial_cmp(&b.Temp).unwrap_or(Ordering::Equal));

    let mut unique: Vec<CurvePoint> = Vec::new();
    for p in cleaned {
        if let Some(last) = unique.last_mut() {
            if (last.Temp - p.Temp).abs() < 0.001 {
                *last = p;
                continue;
            }
        }
        unique.push(p);
    }
    if unique.len() < 2 {
        return default_curve();
    }
    unique
}
