use super::*;

#[test]
fn csd_hit_test_scales_resize_edges_and_supports_win11_snap_layouts_across_dpis() {
    let mut cfg = Win32ChromeConfig::csd_default(true);
    cfg.caption_height_logical_px = 40;
    cfg.maximize_button_rect = Some(Win32ChromeRect::new(720, 4, 36, 32));
    cfg.interactive_rects.push(Win32ChromeRect::new(12, 6, 80, 28));

    // 100% DPI (96): border = 5px, window = 800x600
    assert_eq!(resolve_csd_hit_test(2, 2, 800, 600, 96, false, false, &cfg), HTTOPLEFT);
    assert_eq!(resolve_csd_hit_test(797, 2, 800, 600, 96, false, false, &cfg), HTTOPRIGHT);
    assert_eq!(resolve_csd_hit_test(2, 597, 800, 600, 96, false, false, &cfg), HTBOTTOMLEFT);
    assert_eq!(resolve_csd_hit_test(797, 597, 800, 600, 96, false, false, &cfg), HTBOTTOMRIGHT);
    assert_eq!(resolve_csd_hit_test(400, 2, 800, 600, 96, false, false, &cfg), HTTOP);
    assert_eq!(resolve_csd_hit_test(400, 597, 800, 600, 96, false, false, &cfg), HTBOTTOM);
    assert_eq!(resolve_csd_hit_test(2, 300, 800, 600, 96, false, false, &cfg), HTLEFT);
    assert_eq!(resolve_csd_hit_test(797, 300, 800, 600, 96, false, false, &cfg), HTRIGHT);

    // Win11 Snap Layouts maximize button
    assert_eq!(resolve_csd_hit_test(735, 20, 800, 600, 96, false, false, &cfg), HTMAXBUTTON);
    // Interactive titlebar control stays HTCLIENT
    assert_eq!(resolve_csd_hit_test(40, 20, 800, 600, 96, false, false, &cfg), HTCLIENT);
    // Empty titlebar background drags the window
    assert_eq!(resolve_csd_hit_test(300, 20, 800, 600, 96, false, false, &cfg), HTCAPTION);
    // Content body is HTCLIENT
    assert_eq!(resolve_csd_hit_test(300, 200, 800, 600, 96, false, false, &cfg), HTCLIENT);

    // 150% DPI (144): border = 8px, window = 1200x900, maximize rect scaled to x=1080..1134, y=6..54
    assert_eq!(scale_logical_thickness(5, 144), 8);
    assert_eq!(resolve_csd_hit_test(7, 300, 1200, 900, 144, false, false, &cfg), HTLEFT);
    assert_eq!(resolve_csd_hit_test(1100, 24, 1200, 900, 144, false, false, &cfg), HTMAXBUTTON);
    assert_eq!(resolve_csd_hit_test(60, 24, 1200, 900, 144, false, false, &cfg), HTCLIENT);
    assert_eq!(resolve_csd_hit_test(500, 30, 1200, 900, 144, false, false, &cfg), HTCAPTION);

    // 200% DPI (192): border = 10px, window = 1600x1200
    assert_eq!(scale_logical_thickness(5, 192), 10);
    assert_eq!(resolve_csd_hit_test(9, 9, 1600, 1200, 192, false, false, &cfg), HTTOPLEFT);
    assert_eq!(resolve_csd_hit_test(1470, 30, 1600, 1200, 192, false, false, &cfg), HTMAXBUTTON);
}

#[test]
fn csd_hit_test_suppresses_resize_when_maximized_or_fullscreen() {
    let mut cfg = Win32ChromeConfig::csd_default(false);
    cfg.maximize_button_rect = Some(Win32ChromeRect::new(720, 4, 36, 32));

    // Maximized: top-left pixel is NOT HTTOPLEFT; it is HTCAPTION (drag-to-restore)
    assert_eq!(resolve_csd_hit_test(1, 1, 800, 600, 96, true, false, &cfg), HTCAPTION);
    assert_eq!(resolve_csd_hit_test(730, 15, 800, 600, 96, true, false, &cfg), HTMAXBUTTON);

    // Fullscreen: everything is HTCLIENT (no accidental drag or snap flyout)
    assert_eq!(resolve_csd_hit_test(1, 1, 800, 600, 96, false, true, &cfg), HTCLIENT);
    assert_eq!(resolve_csd_hit_test(730, 15, 800, 600, 96, false, true, &cfg), HTCLIENT);
    assert_eq!(resolve_csd_hit_test(300, 15, 800, 600, 96, false, true, &cfg), HTCLIENT);
}

#[test]
fn csd_nccalcsize_insets_maximized_bounds_without_bleeding_across_monitors() {
    let raw = Rect { left: -8, top: -8, right: 1928, bottom: 1048 };
    // Restored: full rect preserved (0px non-client border)
    assert_eq!(compute_csd_nccalcsize_rect(raw, false, false, 4, 4, 4), raw);
    // Maximized: inset by frame(4) + padded(4) = 8px on all sides -> exact work area
    assert_eq!(
        compute_csd_nccalcsize_rect(raw, true, false, 4, 4, 4),
        Rect { left: 0, top: 0, right: 1920, bottom: 1040 }
    );
    // Fullscreen: never inset even if maximized flag is set
    assert_eq!(compute_csd_nccalcsize_rect(raw, true, true, 4, 4, 4), raw);
}

#[test]
fn dwm_corner_preference_and_resize_edges_map_accurately() {
    assert_eq!(Win32CornerPreference::for_window_state(false, false, false, true), Win32CornerPreference::Round);
    assert_eq!(Win32CornerPreference::for_window_state(true, false, false, true), Win32CornerPreference::RoundSmall);
    assert_eq!(Win32CornerPreference::for_window_state(false, true, false, true), Win32CornerPreference::DoNotRound);
    assert_eq!(Win32CornerPreference::for_window_state(false, false, true, true), Win32CornerPreference::DoNotRound);
    assert_eq!(Win32CornerPreference::for_window_state(false, false, false, false), Win32CornerPreference::DoNotRound);

    assert_eq!(resize_edge_to_ht(X11ResizeEdge::NorthWest), HTTOPLEFT);
    assert_eq!(resize_edge_to_ht(X11ResizeEdge::North), HTTOP);
    assert_eq!(resize_edge_to_ht(X11ResizeEdge::NorthEast), HTTOPRIGHT);
    assert_eq!(resize_edge_to_ht(X11ResizeEdge::East), HTRIGHT);
    assert_eq!(resize_edge_to_ht(X11ResizeEdge::SouthEast), HTBOTTOMRIGHT);
    assert_eq!(resize_edge_to_ht(X11ResizeEdge::South), HTBOTTOM);
    assert_eq!(resize_edge_to_ht(X11ResizeEdge::SouthWest), HTBOTTOMLEFT);
    assert_eq!(resize_edge_to_ht(X11ResizeEdge::West), HTLEFT);

    assert_eq!(rgb_to_dwm_colorref(0x12, 0x34, 0x56), 0x0056_3412);
}

#[test]
fn taskbar_progress_normalizes_bounds_and_flags() {
    let clamped = Win32TaskbarProgress {
        state: Win32TaskbarProgressState::Normal,
        completed: 150,
        total: 100,
    }
    .normalized();
    assert_eq!((clamped.completed, clamped.total, clamped.state.to_tbpf_flags()), (100, 100, TBPF_NORMAL));

    let zero_total = Win32TaskbarProgress {
        state: Win32TaskbarProgressState::Error,
        completed: 42,
        total: 0,
    }
    .normalized();
    assert_eq!((zero_total.completed, zero_total.total, zero_total.state.to_tbpf_flags()), (42, 100, TBPF_ERROR));

    let indet = Win32TaskbarProgress {
        state: Win32TaskbarProgressState::Indeterminate,
        completed: 50,
        total: 100,
    }
    .normalized();
    assert_eq!((indet.completed, indet.total, indet.state.to_tbpf_flags()), (0, 0, TBPF_INDETERMINATE));
}
