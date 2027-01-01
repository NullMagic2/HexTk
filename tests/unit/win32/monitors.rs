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
