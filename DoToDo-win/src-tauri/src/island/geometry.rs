use crate::settings::{IslandSettings, MainWindowSettings, MonitorPref};

/// Physical-pixel rectangle in virtual desktop coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub fn right(self) -> i32 {
        self.x + self.width as i32
    }

    pub fn bottom(self) -> i32 {
        self.y + self.height as i32
    }

    pub fn contains_point(self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    pub name: String,
    pub is_primary: bool,
    /// Work area in physical pixels (`GetMonitorInfo.rcWork`, excludes taskbar).
    pub work_area: Rect,
    /// DPI scale factor (1.0 = 100%, 1.25 = 125%, 1.5 = 150%, 2.0 = 200%).
    pub scale_factor: f64,
}

/// Horizontal edge margin (logical pixels) so the pill/island never clips monitor edges.
pub const HORIZONTAL_MARGIN_LOGICAL: i32 = 8;
/// Snap-to-center threshold (logical pixels) when dragging the unlocked pill horizontally.
pub const CENTER_SNAP_THRESHOLD_LOGICAL: i32 = 24;

/// Pick the target monitor according to user preference, falling back to primary then first.
pub fn select_monitor<'a>(
    monitors: &'a [MonitorInfo],
    pref: &MonitorPref,
    cursor_pos: Option<(i32, i32)>,
) -> Option<&'a MonitorInfo> {
    if monitors.is_empty() {
        return None;
    }
    let primary = || {
        monitors
            .iter()
            .find(|m| m.is_primary)
            .or_else(|| monitors.first())
    };
    match pref {
        MonitorPref::Primary => primary(),
        MonitorPref::Cursor => cursor_pos
            .and_then(|(cx, cy)| monitors.iter().find(|m| m.work_area.contains_point(cx, cy)))
            .or_else(primary),
        MonitorPref::Named(name) => monitors
            .iter()
            .find(|m| m.name == *name)
            .or_else(primary),
    }
}

/// Clamp and center-snap a horizontal offset (logical pixels relative to monitor work-area center).
pub fn snap_offset_x(
    raw_offset_x: i32,
    work_width_logical: u32,
    pill_width_logical: u32,
) -> i32 {
    let half_slack =
        ((work_width_logical as i32 - pill_width_logical as i32) / 2 - HORIZONTAL_MARGIN_LOGICAL)
            .max(0);
    let clamped = raw_offset_x.clamp(-half_slack, half_slack);
    if clamped.abs() <= CENTER_SNAP_THRESHOLD_LOGICAL {
        0
    } else {
        clamped
    }
}

fn to_phys_u32(logical: u32, scale: f64) -> u32 {
    ((logical as f64) * scale).round().max(1.0) as u32
}

fn to_phys_i32(logical: i32, scale: f64) -> i32 {
    ((logical as f64) * scale).round() as i32
}

/// Exact physical-pixel rectangle of the collapsed top pill.
/// Native window is shrunk to this exact rectangle so clicks outside never get swallowed.
pub fn collapsed_pill_rect(monitor: &MonitorInfo, settings: &IslandSettings) -> Rect {
    let scale = monitor.scale_factor.max(0.5);
    let work_w_logical = ((monitor.work_area.width as f64) / scale).round() as u32;
    let offset_x_logical = snap_offset_x(settings.offset_x, work_w_logical, settings.collapsed_width);

    let width = to_phys_u32(settings.collapsed_width, scale).min(monitor.work_area.width);
    let height = to_phys_u32(settings.collapsed_height, scale).min(monitor.work_area.height);
    let margin = to_phys_i32(HORIZONTAL_MARGIN_LOGICAL, scale);

    let centered_x = monitor.work_area.x
        + (monitor.work_area.width as i32 - width as i32) / 2
        + to_phys_i32(offset_x_logical, scale);
    let min_x = monitor.work_area.x + margin;
    let max_x = (monitor.work_area.right() - width as i32 - margin).max(min_x);
    let x = centered_x.clamp(min_x, max_x);
    let y = monitor.work_area.y + to_phys_i32(settings.top_margin, scale);

    Rect {
        x,
        y,
        width,
        height,
    }
}

/// Physical-pixel host window envelope for the expanded Dynamic Island (including CSS shadow pad).
/// Centered horizontally on the collapsed pill center, clamped inside the monitor's work area.
pub fn expanded_host_rect(
    monitor: &MonitorInfo,
    settings: &IslandSettings,
    shadow_pad_logical: u32,
) -> Rect {
    let scale = monitor.scale_factor.max(0.5);
    let pill = collapsed_pill_rect(monitor, settings);
    let pill_center_x = pill.x + (pill.width as i32) / 2;

    let pad = to_phys_u32(shadow_pad_logical, scale);
    let content_w = to_phys_u32(settings.expanded_width, scale);
    let max_h = ((monitor.work_area.height as f64) * settings.expanded_max_height_ratio)
        .round()
        .max(120.0) as u32;

    let width = (content_w + pad * 2).min(monitor.work_area.width);
    let height = (max_h + pad).min(monitor.work_area.height);

    let min_x = monitor.work_area.x;
    let max_x = (monitor.work_area.right() - width as i32).max(min_x);
    let x = (pill_center_x - (width as i32) / 2).clamp(min_x, max_x);

    // Keep the top edge locked to `pill.y` so the capsule morphs downward with zero vertical jump
    // while `pad` provides left/right/bottom breathing room for soft translucent drop shadows.
    let y = pill.y.max(monitor.work_area.y);
    let clamped_h = height.min((monitor.work_area.bottom() - y).max(1) as u32);

    Rect {
        x,
        y,
        width,
        height: clamped_h,
    }
}

/// Collapsed host rectangle for pure-transparent CSS mode (`BackdropKind::None`):
/// keeps the EXACT same `x`, `y`, and `width` as `expanded_host_rect` while clamping `height`
/// to the collapsed pill height, so expanding/collapsing NEVER shifts the HWND horizontally
/// (eliminating 1-frame WebView2 left/right layout jitter). Transparent side margins pass
/// clicks through via `WS_EX_TRANSPARENT`.
pub fn collapsed_host_rect(
    monitor: &MonitorInfo,
    settings: &IslandSettings,
    shadow_pad_logical: u32,
) -> Rect {
    let pill = collapsed_pill_rect(monitor, settings);
    let exp = expanded_host_rect(monitor, settings, shadow_pad_logical);
    Rect {
        x: exp.x,
        y: pill.y,
        width: exp.width,
        height: pill.height,
    }
}

/// Default physical-pixel placement for the compact desktop Main window:
/// docked toward the bottom-right of the monitor work area (above taskbar) with a comfortable margin.
pub fn default_main_window_rect(monitor: &MonitorInfo, settings: &MainWindowSettings) -> Rect {
    let scale = monitor.scale_factor.max(0.5);
    let width = to_phys_u32(settings.width, scale).min(monitor.work_area.width);
    let height = to_phys_u32(settings.height, scale).min(monitor.work_area.height);
    let margin = to_phys_i32(20, scale);

    let x = (monitor.work_area.right() - width as i32 - margin).max(monitor.work_area.x);
    let y = (monitor.work_area.bottom() - height as i32 - margin).max(monitor.work_area.y);
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// Smooth quartic ease-out curve (`0.0..=1.0 -> 0.0..=1.0`), fast initial response with silky settle.
pub fn ease_out_quart(t: f64) -> f64 {
    let clamped = t.clamp(0.0, 1.0);
    1.0 - (1.0 - clamped).powi(4)
}

/// Interpolate two physical rectangles around their horizontal center so the Dynamic Island
/// expands and collapses symmetrically without horizontal drift.
pub fn lerp_rect(from: Rect, to: Rect, t: f64) -> Rect {
    let f = t.clamp(0.0, 1.0);
    let from_cx = from.x as f64 + (from.width as f64) * 0.5;
    let to_cx = to.x as f64 + (to.width as f64) * 0.5;
    let cx = from_cx + (to_cx - from_cx) * f;

    let width = ((from.width as f64) + ((to.width as f64) - (from.width as f64)) * f)
        .round()
        .max(1.0) as u32;
    let height = ((from.height as f64) + ((to.height as f64) - (from.height as f64)) * f)
        .round()
        .max(1.0) as u32;
    let x = (cx - (width as f64) * 0.5).round() as i32;
    let y = ((from.y as f64) + ((to.y as f64) - (from.y as f64)) * f).round() as i32;

    Rect {
        x,
        y,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(name: &str, primary: bool, x: i32, y: i32, w: u32, h: u32, scale: f64) -> MonitorInfo {
        MonitorInfo {
            name: name.into(),
            is_primary: primary,
            work_area: Rect {
                x,
                y,
                width: w,
                height: h,
            },
            scale_factor: scale,
        }
    }

    #[test]
    fn collapsed_pill_centers_cleanly_across_dpi_scales() {
        let settings = IslandSettings::default();
        for (scale, expected_w, expected_h) in [
            (1.0, 268, 30),
            (1.25, 335, 38),
            (1.5, 402, 45),
            (2.0, 536, 60),
        ] {
            let m = mon("DISPLAY1", true, 0, 0, 1920, 1032, scale);
            let r = collapsed_pill_rect(&m, &settings);
            assert_eq!(r.width, expected_w);
            assert_eq!(r.height, expected_h);
            assert_eq!(r.x, (1920 - expected_w as i32) / 2);
            assert_eq!(r.y, (4.0 * scale).round() as i32);
        }
    }

    #[test]
    fn center_snap_and_edge_clamping_work() {
        assert_eq!(snap_offset_x(20, 1920, 268), 0);
        assert_eq!(snap_offset_x(-24, 1920, 268), 0);
        assert_eq!(snap_offset_x(120, 1920, 268), 120);
        // Very large offset clamps to work area minus horizontal margin.
        let max_offset = (1920 - 268) / 2 - HORIZONTAL_MARGIN_LOGICAL;
        assert_eq!(snap_offset_x(5000, 1920, 268), max_offset);
        assert_eq!(snap_offset_x(-5000, 1920, 268), -max_offset);
    }

    #[test]
    fn expanded_host_respects_work_area_with_top_or_left_taskbar() {
        let mut settings = IslandSettings::default();
        settings.offset_x = 900; // pushed near right edge
        // Left taskbar of 64px, top taskbar of 48px
        let m = mon("DISPLAY1", true, 64, 48, 1856, 1032, 1.0);
        let pill = collapsed_pill_rect(&m, &settings);
        let host = expanded_host_rect(&m, &settings, 24);
        let collapsed_host = collapsed_host_rect(&m, &settings, 24);
        assert!(host.x >= m.work_area.x);
        assert!(host.right() <= m.work_area.right());
        assert!(host.y >= m.work_area.y);
        assert!(host.bottom() <= m.work_area.bottom());
        assert!(pill.right() <= m.work_area.right());
        assert_eq!(collapsed_host.x, host.x);
        assert_eq!(collapsed_host.width, host.width);
        assert_eq!(collapsed_host.y, pill.y);
        assert_eq!(collapsed_host.height, pill.height);
    }

    #[test]
    fn monitor_selection_supports_primary_cursor_named_and_fallback() {
        let mons = vec![
            mon("LEFT", false, -1920, 0, 1920, 1040, 1.0),
            mon("MAIN", true, 0, 0, 2560, 1400, 1.25),
        ];
        assert_eq!(
            select_monitor(&mons, &MonitorPref::Primary, None).unwrap().name,
            "MAIN"
        );
        assert_eq!(
            select_monitor(&mons, &MonitorPref::Cursor, Some((-500, 300)))
                .unwrap()
                .name,
            "LEFT"
        );
        assert_eq!(
            select_monitor(&mons, &MonitorPref::Named("MISSING".into()), None)
                .unwrap()
                .name,
            "MAIN"
        );
    }

    #[test]
    fn ease_and_lerp_rect_interpolate_symmetrically() {
        let pill = Rect {
            x: 826,
            y: 4,
            width: 268,
            height: 30,
        };
        let exp = Rect {
            x: 768,
            y: 4,
            width: 384,
            height: 220,
        };
        assert_eq!(lerp_rect(pill, exp, 0.0), pill);
        assert_eq!(lerp_rect(pill, exp, 1.0), exp);
        let mid = lerp_rect(pill, exp, 0.5);
        assert_eq!(mid.width, 326);
        assert_eq!(mid.height, 125);
        // Center stays locked at 960px throughout the morph.
        assert_eq!(mid.x + (mid.width as i32) / 2, 960);
        assert!((ease_out_quart(0.0) - 0.0).abs() < 1e-9);
        assert!((ease_out_quart(1.0) - 1.0).abs() < 1e-9);
        assert!(ease_out_quart(0.5) > 0.9);

        let m = mon("MAIN", true, 0, 0, 1920, 1032, 1.0);
        let main_r = default_main_window_rect(&m, &MainWindowSettings::default());
        assert_eq!(main_r.width, 390);
        assert_eq!(main_r.height, 560);
        assert_eq!(main_r.x, 1920 - 390 - 20);
        assert_eq!(main_r.y, 1032 - 560 - 20);
    }
}
