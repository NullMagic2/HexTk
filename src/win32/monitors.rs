//! Per-Monitor V2 DPI scaling, multi-monitor geometry, and ICC color profile loading for Win32.
//!
//! All `unsafe` Win32 monitor/GDI calls live inside `crate::win32::ffi`; this module stays
//! `#![deny(unsafe_code)]` and performs all fractional scaling, virtual-desktop bounds,
//! monitor selection, and ICC parsing in cross-platform Rust.

#![deny(unsafe_code)]
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use crate::geometry::PixelRect;
use crate::icc::{IccProfile, MAX_ICC_PROFILE_BYTES};
use crate::identity::OwnerId;
use crate::scaling::ScaleFactor;
use crate::x11::outputs::{
    X11Output, X11OutputIcc, X11OutputIccState, X11OutputId, X11OutputProfileSource,
    X11OutputScaleSource, X11OutputSnapshot, X11RandrMonitor,
};
use crate::x11::xsettings::X11DesktopSettings;
use crate::x11::{X11PeerWindow, X11ScreenIccState};
use std::sync::Arc;

/// Snapshot of a single Windows display monitor discovered via `EnumDisplayMonitors`,
/// `GetMonitorInfoW`, `GetDpiForMonitor`, `EnumDisplaySettingsW`, and `GetICMProfileW`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Win32MonitorInfo {
    pub id: u32,
    pub device_name: String,
    pub primary: bool,
    /// Physical monitor bounds `(x, y, width, height)` in virtual-desktop coordinates.
    pub bounds: [i32; 4],
    /// Physical work area `(x, y, width, height)` excluding taskbar / docked appbars.
    pub work_area: [i32; 4],
    pub dpi_x: u32,
    pub dpi_y: u32,
    /// Refresh rate in millihertz (e.g., `60_000` for 60 Hz, `144_000` for 144 Hz).
    pub refresh_mhz: i32,
    pub width_mm: u32,
    pub height_mm: u32,
    pub icc_path: Option<String>,
}

impl Win32MonitorInfo {
    /// Constructs a synthetic primary monitor when OS enumeration yields none.
    pub(crate) fn fallback(width: u16, height: u16, dpi: u32) -> Self {
        let dpi = dpi.max(48);
        let (w_mm, h_mm) = pixels_to_millimeters(u32::from(width), u32::from(height), dpi, dpi);
        Self {
            id: 1,
            device_name: "win32-0".to_owned(),
            primary: true,
            bounds: [0, 0, i32::from(width), i32::from(height)],
            work_area: [0, 0, i32::from(width), i32::from(height)],
            dpi_x: dpi,
            dpi_y: dpi,
            refresh_mhz: 60_000,
            width_mm: w_mm,
            height_mm: h_mm,
            icc_path: None,
        }
    }

    /// Exact reduced rational scale factor from this monitor's effective DPI (`dpi / 96`).
    pub(crate) fn scale_factor(&self) -> ScaleFactor {
        dpi_to_scale_factor(self.dpi_x.max(self.dpi_y))
    }
}

/// Converts a Windows effective DPI value (96 = 100%, 120 = 125%, 144 = 150%, 168 = 175%,
/// 192 = 200%, 240 = 250%) into an exact lowest-terms `ScaleFactor`.
pub(crate) fn dpi_to_scale_factor(dpi: u32) -> ScaleFactor {
    ScaleFactor::new(dpi.clamp(48, 960), 96).unwrap_or_default()
}

/// Estimates physical dimensions in millimeters from pixel dimensions and DPI.
pub(crate) fn pixels_to_millimeters(width_px: u32, height_px: u32, dpi_x: u32, dpi_y: u32) -> (u32, u32) {
    let conv = |px: u32, dpi: u32| -> u32 {
        let dpi = u64::from(dpi.max(48));
        ((u64::from(px) * 254 + dpi * 5) / (dpi * 10)).clamp(1, u64::from(u16::MAX)) as u32
    };
    (conv(width_px, dpi_x), conv(height_px, dpi_y))
}

/// Parses raw ICC profile bytes into an `X11OutputIcc` record.
pub(crate) fn icc_from_bytes(bytes: Vec<u8>) -> X11OutputIcc {
    if bytes.is_empty() {
        return empty_icc();
    }
    if bytes.len() > MAX_ICC_PROFILE_BYTES {
        return X11OutputIcc {
            source: X11OutputProfileSource::ExplicitProfile,
            atom: None,
            property_type: 0,
            format: 8,
            bytes_after: (bytes.len() - MAX_ICC_PROFILE_BYTES) as u32,
            bytes: Arc::from([]),
            state: X11OutputIccState::Incomplete,
        };
    }
    let state = match IccProfile::parse(&bytes) {
        Ok(profile) => X11OutputIccState::Parsed(Arc::new(profile)),
        Err(err) => X11OutputIccState::Rejected(Arc::new(err)),
    };
    X11OutputIcc {
        source: X11OutputProfileSource::ExplicitProfile,
        atom: None,
        property_type: 0,
        format: 8,
        bytes_after: 0,
        bytes: bytes.into(),
        state,
    }
}

/// Loads and parses a monitor's ICC profile file from disk if present.
pub(crate) fn load_icc_from_path(path: Option<&str>) -> X11OutputIcc {
    let Some(path) = path.filter(|p| !p.trim().is_empty()) else {
        return empty_icc();
    };
    match std::fs::read(path) {
        Ok(bytes) => icc_from_bytes(bytes),
        Err(_) => empty_icc(),
    }
}

pub(crate) fn empty_icc() -> X11OutputIcc {
    X11OutputIcc {
        source: X11OutputProfileSource::SingleOutputRoot,
        atom: None,
        property_type: 0,
        format: 0,
        bytes_after: 0,
        bytes: Arc::from([]),
        state: X11OutputIccState::Absent,
    }
}

/// Returns the primary monitor's ICC state for `ReadScreenIccProfile`.
pub(crate) fn primary_screen_icc_state(monitors: &[Win32MonitorInfo]) -> X11ScreenIccState {
    let primary = monitors.iter().find(|m| m.primary).or_else(|| monitors.first());
    let Some(path) = primary.and_then(|m| m.icc_path.as_deref()) else {
        return X11ScreenIccState::Absent;
    };
    let Ok(bytes) = std::fs::read(path) else {
        return X11ScreenIccState::Absent;
    };
    if bytes.is_empty() {
        return X11ScreenIccState::Absent;
    }
    if bytes.len() > MAX_ICC_PROFILE_BYTES {
        return X11ScreenIccState::Incomplete;
    }
    match IccProfile::parse(&bytes) {
        Ok(profile) => X11ScreenIccState::Parsed(Arc::new(profile)),
        Err(err) => X11ScreenIccState::ProfileRejected(err),
    }
}

/// Finds the monitor containing physical point `(x, y)`, falling back to the primary monitor.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn monitor_at_point(monitors: &[Win32MonitorInfo], x: i32, y: i32) -> Option<&Win32MonitorInfo> {
    monitors
        .iter()
        .find(|m| {
            let [mx, my, mw, mh] = m.bounds;
            x >= mx && y >= my && x < mx.saturating_add(mw) && y < my.saturating_add(mh)
        })
        .or_else(|| monitors.iter().find(|m| m.primary))
        .or_else(|| monitors.first())
}

/// Finds the monitor with the largest overlap area with a physical rectangle `(x, y, w, h)`.
pub(crate) fn monitor_for_rect(
    monitors: &[Win32MonitorInfo],
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> Option<&Win32MonitorInfo> {
    let (rx1, ry1) = (x.saturating_add(w.max(1)), y.saturating_add(h.max(1)));
    monitors
        .iter()
        .max_by_key(|m| {
            let [mx, my, mw, mh] = m.bounds;
            let ix = (rx1.min(mx.saturating_add(mw)) - x.max(mx)).max(0) as i64;
            let iy = (ry1.min(my.saturating_add(mh)) - y.max(my)).max(0) as i64;
            (ix * iy, m.primary)
        })
        .filter(|m| {
            let [mx, my, mw, mh] = m.bounds;
            let ix = (rx1.min(mx.saturating_add(mw)) - x.max(mx)).max(0);
            let iy = (ry1.min(my.saturating_add(mh)) - y.max(my)).max(0);
            ix > 0 && iy > 0
        })
        .or_else(|| monitors.iter().find(|m| m.primary))
        .or_else(|| monitors.first())
}

/// Computes virtual desktop `(width, height, width_mm, height_mm)` across all monitors.
pub(crate) fn virtual_desktop_extents(
    monitors: &[Win32MonitorInfo],
    fallback_w: u16,
    fallback_h: u16,
    fallback_dpi: u32,
) -> (u16, u16, u16, u16) {
    if monitors.is_empty() {
        let (w_mm, h_mm) =
            pixels_to_millimeters(u32::from(fallback_w), u32::from(fallback_h), fallback_dpi, fallback_dpi);
        return (fallback_w.max(1), fallback_h.max(1), w_mm as u16, h_mm as u16);
    }
    let min_x = monitors.iter().map(|m| m.bounds[0]).min().unwrap_or(0);
    let min_y = monitors.iter().map(|m| m.bounds[1]).min().unwrap_or(0);
    let max_x = monitors.iter().map(|m| m.bounds[0].saturating_add(m.bounds[2])).max().unwrap_or(1);
    let max_y = monitors.iter().map(|m| m.bounds[1].saturating_add(m.bounds[3])).max().unwrap_or(1);
    let width = (max_x - min_x).clamp(1, i32::from(u16::MAX)) as u16;
    let height = (max_y - min_y).clamp(1, i32::from(u16::MAX)) as u16;
    let primary = monitors.iter().find(|m| m.primary).unwrap_or(&monitors[0]);
    let w_mm = primary.width_mm.clamp(1, u32::from(u16::MAX)) as u16;
    let h_mm = primary.height_mm.clamp(1, u32::from(u16::MAX)) as u16;
    (width, height, w_mm, h_mm)
}

/// Builds a complete `X11OutputSnapshot` covering all enumerated Windows monitors with
/// per-monitor fractional `ScaleFactor`, refresh rates, physical dimensions, and ICC profiles.
pub(crate) fn build_output_snapshot(
    owner: OwnerId,
    root_id: u32,
    timestamp: u32,
    monitors: &[Win32MonitorInfo],
    fallback_w: u16,
    fallback_h: u16,
    fallback_dpi: u32,
    desktop: X11DesktopSettings,
) -> X11OutputSnapshot {
    let root = X11PeerWindow::from_parts(owner, root_id);
    let fallback_list;
    let list: &[Win32MonitorInfo] = if monitors.is_empty() {
        fallback_list = [Win32MonitorInfo::fallback(fallback_w, fallback_h, fallback_dpi)];
        &fallback_list
    } else {
        monitors
    };
    let (_, _, smw, smh) = virtual_desktop_extents(list, fallback_w, fallback_h, fallback_dpi);
    let identity = [65_536, 0, 0, 0, 65_536, 0, 0, 0, 65_536];
    let mut outputs = Vec::with_capacity(list.len());
    let mut randr_monitors = Vec::with_capacity(list.len());

    for (idx, m) in list.iter().enumerate() {
        let [x, y, w, h] = m.bounds;
        let bounds = PixelRect::new(i64::from(x), i64::from(y), w.max(1) as u32, h.max(1) as u32)
            .unwrap_or_else(|_| PixelRect::new(0, 0, 1920, 1080).unwrap());
        let scale = m.scale_factor();
        let scale_source = if scale.numerator() != scale.denominator() {
            X11OutputScaleSource::DesktopDefault
        } else {
            X11OutputScaleSource::DefaultPolicy
        };
        let crtc = m.id.max((idx as u32) + 1);
        let name = if m.device_name.is_empty() {
            format!("win32-{idx}")
        } else {
            m.device_name.clone()
        };
        let mm = (m.width_mm.max(1), m.height_mm.max(1));
        let icc = load_icc_from_path(m.icc_path.as_deref());
        outputs.push(X11Output {
            id: X11OutputId::from_parts(owner, root_id, crtc),
            name: name.clone(),
            crtc,
            primary: m.primary,
            bounds,
            millimeters: mm,
            refresh_rate_millihz: m.refresh_mhz.max(1_000),
            subpixel: 1,
            manufacturer: None,
            model: Some("Win32 Display".to_owned()),
            rotation: 1,
            current_transform: identity,
            scale,
            scale_source,
            desktop_default: None,
            icc,
        });
        randr_monitors.push(X11RandrMonitor {
            name,
            primary: m.primary,
            automatic: true,
            bounds,
            millimeters: mm,
            outputs: vec![crtc],
        });
    }

    X11OutputSnapshot {
        root,
        version: (1, 5),
        first_event: 0,
        timestamp,
        config_timestamp: timestamp,
        stable_topology: true,
        screen_millimeters: Some((smw, smh)),
        desktop: Some(desktop),
        outputs,
        monitors: Some(randr_monitors),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_dual_monitors() -> Vec<Win32MonitorInfo> {
        vec![
            Win32MonitorInfo {
                id: 1,
                device_name: r"\\.\DISPLAY1".to_owned(),
                primary: true,
                bounds: [0, 0, 1920, 1080],
                work_area: [0, 0, 1920, 1040],
                dpi_x: 96,
                dpi_y: 96,
                refresh_mhz: 60_000,
                width_mm: 508,
                height_mm: 286,
                icc_path: None,
            },
            Win32MonitorInfo {
                id: 2,
                device_name: r"\\.\DISPLAY2".to_owned(),
                primary: false,
                bounds: [1920, 0, 3840, 2160],
                work_area: [1920, 0, 3840, 2100],
                dpi_x: 144,
                dpi_y: 144,
                refresh_mhz: 144_000,
                width_mm: 677,
                height_mm: 381,
                icc_path: None,
            },
        ]
    }

    #[test]
    fn dpi_to_scale_factor_produces_exact_fractional_ratios() {
        assert_eq!(dpi_to_scale_factor(96), ScaleFactor::new(1, 1).unwrap());
        assert_eq!(dpi_to_scale_factor(120), ScaleFactor::new(5, 4).unwrap());
        assert_eq!(dpi_to_scale_factor(144), ScaleFactor::new(3, 2).unwrap());
        assert_eq!(dpi_to_scale_factor(168), ScaleFactor::new(7, 4).unwrap());
        assert_eq!(dpi_to_scale_factor(192), ScaleFactor::new(2, 1).unwrap());
        assert_eq!(dpi_to_scale_factor(240), ScaleFactor::new(5, 2).unwrap());
    }

    #[test]
    fn multi_monitor_selection_and_snapshot_preserve_per_monitor_scale_and_refresh() {
        let monitors = sample_dual_monitors();
        assert_eq!(monitor_at_point(&monitors, 100, 100).unwrap().id, 1);
        assert_eq!(monitor_at_point(&monitors, 2500, 500).unwrap().id, 2);
        // Window mostly on the 4K 150% secondary monitor resolves to monitor 2
        assert_eq!(monitor_for_rect(&monitors, 1800, 100, 800, 600).unwrap().id, 2);

        let (vw, vh, ..) = virtual_desktop_extents(&monitors, 1920, 1080, 96);
        assert_eq!((vw, vh), (5760, 2160));

        let desktop = X11DesktopSettings {
            selection: None,
            property: None,
            manager: None,
            final_manager: None,
            serial: None,
            window_scale: Some(dpi_to_scale_factor(96)),
            stable_owner: true,
            bytes: Arc::from([]),
            error: None,
            requests: Vec::new(),
            entries: Vec::new(),
        };
        let snap = build_output_snapshot(OwnerId::new(), 1, 0, &monitors, 1920, 1080, 96, desktop);
        assert_eq!(snap.outputs.len(), 2);
        assert_eq!(snap.outputs[0].scale, ScaleFactor::new(1, 1).unwrap());
        assert_eq!(snap.outputs[0].refresh_rate_millihz, 60_000);
        assert_eq!(snap.outputs[1].scale, ScaleFactor::new(3, 2).unwrap());
        assert_eq!(snap.outputs[1].refresh_rate_millihz, 144_000);
    }

    #[test]
    fn icc_from_bytes_rejects_corrupt_and_handles_empty() {
        assert!(matches!(icc_from_bytes(Vec::new()).state, X11OutputIccState::Absent));
        assert!(matches!(icc_from_bytes(vec![1, 2, 3, 4]).state, X11OutputIccState::Rejected(_)));
    }
}
