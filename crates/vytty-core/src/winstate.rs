//! The window comes back as it was closed: same restored size and position,
//! maximized if it was (window-state.json in the data folder). This is the
//! logic only; the app reads the window and the monitors (src-tauri).
//!
//! The restored ("normal") rectangle is kept in physical pixels together with
//! the scale factor of the monitor it was on: positions are only meaningful in
//! physical pixels when monitors have different scale factors, while the size
//! is given back in logical pixels, so a changed display scaling keeps the
//! window's apparent size (as Windows itself does).
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const FILE_NAME: &str = "window-state.json";
/// Logical pixels; the window cannot be made smaller.
pub const MIN_SIZE: (f64, f64) = (760.0, 480.0);
/// Logical pixels, for the first start.
pub const DEFAULT_SIZE: (f64, f64) = (1360.0, 860.0);
/// Logical pixels of the top of the window that must be on a monitor, so the
/// title bar can be grabbed.
const TITLE_BAR: f64 = 30.0;
const MIN_VISIBLE_WIDTH: f64 = 100.0;

/// The restored window: outer position and inner size in physical pixels.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct WindowState {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Scale factor of the monitor the window was on.
    pub scale: f64,
    pub maximized: bool,
}

/// A monitor's work area (without task bars), physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

/// How to create the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Inner size, logical pixels.
    pub width: f64,
    pub height: f64,
    /// Outer position, logical pixels for the window builder (`None`: centred).
    pub position: Option<(f64, f64)>,
    /// The same position in physical pixels, exact on any monitor.
    pub physical: Option<(i32, i32)>,
    pub maximized: bool,
}

fn plausible(s: &WindowState) -> bool {
    let coord = |v: i32| v.unsigned_abs() <= 1_000_000;
    s.scale.is_finite() && (0.25..=8.0).contains(&s.scale) && (1..=100_000).contains(&s.width) && (1..=100_000).contains(&s.height) && coord(s.x) && coord(s.y)
}

/// A saved state, if it makes sense (anything else: the defaults).
pub fn parse(text: &str) -> Option<WindowState> {
    let s: WindowState = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    plausible(&s).then_some(s)
}

pub fn load(file: &Path) -> Option<WindowState> {
    parse(&std::fs::read_to_string(file).ok()?)
}

pub fn save(file: &Path, s: &WindowState) -> std::io::Result<()> {
    crate::util::write_json(file, &serde_json::to_value(s).map_err(std::io::Error::other)?)
}

fn overlap(a0: i64, a1: i64, b0: i64, b1: i64) -> i64 {
    (a1.min(b1) - a0.max(b0)).max(0)
}

/// How much of the window's title bar lies on the monitor (physical pixels²);
/// 0 when too little of it does to grab it.
fn title_bar_on(s: &WindowState, m: &Monitor) -> i64 {
    let bar = (TITLE_BAR * s.scale).round() as i64;
    let (x, y, w) = (s.x as i64, s.y as i64, s.width as i64);
    let (mx, my) = (m.x as i64, m.y as i64);
    let ix = overlap(x, x + w, mx, mx + m.width as i64);
    let iy = overlap(y, y + bar, my, my + m.height as i64);
    let need_x = ((MIN_VISIBLE_WIDTH * s.scale).round() as i64).min(w);
    if ix >= need_x && iy * 2 >= bar {
        ix * iy
    } else {
        0
    }
}

/// The restored window on the monitor it was maximized on: as it is when it is
/// there already, else in its middle.
pub fn brought_to(s: &WindowState, m: &Monitor) -> WindowState {
    let (cx, cy) = (s.x as i64 + s.width as i64 / 2, s.y as i64 + s.height as i64 / 2);
    let inside = |v: i64, from: i32, size: u32| (from as i64..from as i64 + size as i64).contains(&v);
    if inside(cx, m.x, m.width) && inside(cy, m.y, m.height) {
        return *s;
    }
    let size = |v: u32, max: u32| ((v as f64 / s.scale * m.scale).round() as u32).min(max);
    let (width, height) = (size(s.width, m.width), size(s.height, m.height));
    WindowState { x: m.x + ((m.width - width) / 2) as i32, y: m.y + ((m.height - height) / 2) as i32, width, height, scale: m.scale, ..*s }
}

/// Fits a logical size between the minimum and the monitor's work area.
fn fit(size: (f64, f64), m: Option<&Monitor>) -> (f64, f64) {
    let (mut w, mut h) = size;
    if let Some(m) = m {
        w = w.min(m.width as f64 / m.scale);
        h = h.min(m.height as f64 / m.scale);
    }
    (w.max(MIN_SIZE.0).round(), h.max(MIN_SIZE.1).round())
}

/// Where the window goes: the saved place when its title bar is still on one
/// of the monitors (a disconnected monitor or a lower resolution must not
/// leave it off-screen), otherwise centred on the primary monitor. The size
/// is kept within the minimum and the monitor.
pub fn placement(saved: Option<&WindowState>, monitors: &[Monitor], primary: Option<&Monitor>) -> Placement {
    let primary = primary.or(monitors.first());
    let Some(s) = saved.filter(|s| plausible(s)) else {
        let (width, height) = fit(DEFAULT_SIZE, primary);
        return Placement { width, height, position: None, physical: None, maximized: false };
    };
    let logical = (s.width as f64 / s.scale, s.height as f64 / s.scale);
    let on = monitors.iter().map(|m| (title_bar_on(s, m), m)).filter(|(a, _)| *a > 0).max_by_key(|(a, _)| *a).map(|(_, m)| m);
    match on {
        Some(m) => {
            let (width, height) = fit(logical, Some(m));
            Placement { width, height, position: Some((s.x as f64 / m.scale, s.y as f64 / m.scale)), physical: Some((s.x, s.y)), maximized: s.maximized }
        }
        None => {
            let (width, height) = fit(logical, primary);
            Placement { width, height, position: None, physical: None, maximized: s.maximized }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(x: i32, y: i32, w: u32, h: u32, scale: f64, maximized: bool) -> WindowState {
        WindowState { x, y, width: w, height: h, scale, maximized }
    }

    fn mon(x: i32, y: i32, w: u32, h: u32, scale: f64) -> Monitor {
        Monitor { x, y, width: w, height: h, scale }
    }

    #[test]
    fn maximized_on_the_other_monitor() {
        let (left, right) = (mon(0, 0, 1920, 1040, 1.0), mon(1920, 0, 3840, 2080, 2.0));
        let s = state(100, 100, 1000, 800, 1.0, true);
        assert_eq!(brought_to(&s, &left), s);
        let there = brought_to(&s, &right);
        assert_eq!(there, state(1920 + 920, 240, 2000, 1600, 2.0, true));
        let p = placement(Some(&there), &[left, right], Some(&left));
        assert_eq!((p.physical, p.width, p.height, p.maximized), (Some((2840, 240)), 1000.0, 800.0, true));
        assert_eq!(brought_to(&there, &right), there);
    }

    #[test]
    fn parse_accepts_ours_and_refuses_nonsense() {
        let s = state(120, 80, 1400, 900, 1.25, true);
        assert_eq!(parse(&serde_json::to_string(&s).unwrap()), Some(s));
        assert_eq!(parse("\u{feff}{\"x\":1,\"y\":2,\"width\":800,\"height\":600,\"scale\":1,\"maximized\":false}"), Some(state(1, 2, 800, 600, 1.0, false)));
        for bad in [
            "",
            "{}",
            "not json",
            r#"{"x":1,"y":2,"width":0,"height":600,"scale":1,"maximized":false}"#,
            r#"{"x":1,"y":2,"width":800,"height":600,"scale":0,"maximized":false}"#,
            r#"{"x":1,"y":2,"width":800,"height":600,"scale":100,"maximized":false}"#,
            r#"{"x":1.5,"y":2,"width":800,"height":600,"scale":1,"maximized":false}"#,
            r#"{"x":-2000000,"y":2,"width":800,"height":600,"scale":1,"maximized":false}"#,
            r#"{"x":1,"y":2,"width":-800,"height":600,"scale":1,"maximized":false}"#,
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn save_and_load() {
        let dir = std::env::temp_dir().join(format!("vytty-winstate-{}", crate::util::uid()));
        let f = dir.join(FILE_NAME);
        assert_eq!(load(&f), None);
        let s = state(-1800, 40, 1200, 700, 1.0, false);
        save(&f, &s).unwrap();
        assert_eq!(load(&f), Some(s));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn first_start_is_centred_and_fits_the_screen() {
        let p = placement(None, &[mon(0, 0, 1920, 1040, 1.0)], None);
        assert_eq!(p, Placement { width: 1360.0, height: 860.0, position: None, physical: None, maximized: false });
        // A small laptop screen at 125 %: 1093 x 584 logical.
        let small = mon(0, 0, 1366, 730, 1.25);
        let p = placement(None, &[small], Some(&small));
        assert_eq!((p.width, p.height), (1093.0, 584.0));
        // Never below the minimum, even on a tiny screen.
        let tiny = mon(0, 0, 800, 600, 1.5);
        let p = placement(None, &[tiny], Some(&tiny));
        assert_eq!((p.width, p.height), MIN_SIZE);
    }

    #[test]
    fn saved_place_comes_back_exactly() {
        let monitors = [mon(0, 0, 1920, 1040, 1.0)];
        let p = placement(Some(&state(200, 100, 1300, 800, 1.0, false)), &monitors, None);
        assert_eq!(p, Placement { width: 1300.0, height: 800.0, position: Some((200.0, 100.0)), physical: Some((200, 100)), maximized: false });
        let p = placement(Some(&state(200, 100, 1300, 800, 1.0, true)), &monitors, None);
        assert!(p.maximized && p.physical == Some((200, 100)));
        // Snapped to the left edge: the invisible border puts it a few pixels off.
        let p = placement(Some(&state(-7, 0, 960, 1033, 1.0, false)), &monitors, None);
        assert_eq!(p.physical, Some((-7, 0)));
    }

    #[test]
    fn mixed_scale_monitors() {
        // A 4K laptop at 150 % with a 100 % monitor to its right.
        let laptop = mon(0, 0, 3840, 2080, 1.5);
        let right = mon(3840, 0, 1920, 1040, 1.0);
        let monitors = [laptop, right];
        // On the 100 % monitor: logical = physical there.
        let p = placement(Some(&state(4000, 100, 1200, 800, 1.0, false)), &monitors, Some(&laptop));
        assert_eq!(p.position, Some((4000.0, 100.0)));
        assert_eq!((p.width, p.height), (1200.0, 800.0));
        // On the laptop: position and size in its logical pixels.
        let p = placement(Some(&state(300, 150, 2100, 1350, 1.5, false)), &monitors, Some(&laptop));
        assert_eq!(p.position, Some((200.0, 100.0)));
        assert_eq!(p.physical, Some((300, 150)));
        assert_eq!((p.width, p.height), (1400.0, 900.0));
        // Mostly on the right monitor: that monitor's scale.
        let p = placement(Some(&state(3700, 50, 1200, 800, 1.0, false)), &monitors, Some(&laptop));
        assert_eq!(p.position, Some((3700.0, 50.0)));
    }

    #[test]
    fn disconnected_monitor_falls_back_to_centred() {
        // The window was on a second monitor at the right that is gone now.
        let primary = mon(0, 0, 1920, 1040, 1.0);
        let saved = state(2200, 100, 1500, 900, 1.0, true);
        let p = placement(Some(&saved), &[primary], Some(&primary));
        assert_eq!(p, Placement { width: 1500.0, height: 900.0, position: None, physical: None, maximized: true });
        // A second monitor that was on the left (negative coordinates).
        let p = placement(Some(&state(-1500, 200, 1200, 800, 1.0, false)), &[primary], Some(&primary));
        assert_eq!(p.position, None);
        // Only a sliver on screen, or the title bar above the top: not reachable.
        assert_eq!(placement(Some(&state(1880, 100, 1200, 800, 1.0, false)), &[primary], None).position, None);
        assert_eq!(placement(Some(&state(100, -25, 1200, 800, 1.0, false)), &[primary], None).position, None);
        assert_eq!(placement(Some(&state(100, 1030, 1200, 800, 1.0, false)), &[primary], None).position, None);
        // Minimized windows report -32000 on Windows.
        assert_eq!(placement(Some(&state(-32000, -32000, 1200, 800, 1.0, false)), &[primary], None).position, None);
        // Partly off the right edge but grabbable: kept where it was.
        assert_eq!(placement(Some(&state(1500, 100, 1200, 800, 1.0, false)), &[primary], None).physical, Some((1500, 100)));
        // No monitor information at all: centred.
        assert_eq!(placement(Some(&state(100, 100, 1200, 800, 1.0, false)), &[], None).position, None);
    }

    #[test]
    fn size_is_clamped_to_minimum_and_monitor() {
        let m = mon(0, 0, 1920, 1040, 1.0);
        let p = placement(Some(&state(10, 10, 300, 200, 1.0, false)), &[m], None);
        assert_eq!((p.width, p.height), MIN_SIZE);
        let p = placement(Some(&state(10, 10, 2500, 1600, 1.0, false)), &[m], None);
        assert_eq!((p.width, p.height), (1920.0, 1040.0));
        // Saved at 100 %, the monitor is at 200 % now: the logical size stays,
        // limited by what fits.
        let hidpi = mon(0, 0, 3840, 2080, 2.0);
        let p = placement(Some(&state(10, 10, 1200, 800, 1.0, false)), &[hidpi], None);
        assert_eq!((p.width, p.height), (1200.0, 800.0));
        assert_eq!(p.position, Some((5.0, 5.0)));
    }
}
