use super::*;
use crate::css::CssState;
use crate::effects::ReflectionEffect;
use crate::gdk_desktop::GdkDisplay;
use crate::settings::SettingsRegistry;
use crate::widget::WidgetState;
use std::sync::Mutex;

static GLOBAL_MOTION_TEST_LOCK: Mutex<()> = Mutex::new(());

struct ResetGlobalMotion;
impl Drop for ResetGlobalMotion {
    fn drop(&mut self) { let _ = set_motion_settings(MotionSettings::default()); }
}

#[test]
fn fx23_master_controls_preserve_saved_values_and_disable_mid_transition_with_zero_wakeups() {
    let _lock = GLOBAL_MOTION_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _reset = ResetGlobalMotion;

    for curve in [
        EasingCurve::Linear, EasingCurve::EaseOutCubic, EasingCurve::EaseInOutCubic,
        EasingCurve::EaseOutQuint, EasingCurve::SpringCriticallyDamped,
        EasingCurve::CubicBezier(0.2, 0.8, 0.2, 1.0),
    ] {
        assert_eq!((curve.sample(0.0), curve.sample(1.0)), (0.0, 1.0));
        assert!((0.0..=1.05).contains(&curve.sample(0.5)));
    }

    let tuned = MotionSettings::full()
        .with_speed_scale(2.0)
        .with_button_timings(180.0, 90.0, 200.0)
        .with_popup_transition(PopupTransitionMode::Slide, 220.0, 150.0);
    assert!(tuned.effective_motion_enabled());
    assert!((tuned.scale_duration_ms(180.0) - 90.0).abs() < 1e-4);

    let toggled_off = tuned.with_enabled(false);
    assert!(!toggled_off.effective_motion_enabled());
    assert_eq!(toggled_off.scale_duration_ms(180.0), 0.0);
    assert_eq!(toggled_off.with_enabled(true), tuned);

    let reduced = tuned.with_reduced_motion(true);
    assert!(!reduced.effective_motion_enabled());
    assert_eq!(reduced.scale_duration_ms(180.0), 0.0);
    assert_eq!(reduced.with_reduced_motion(false), tuned);

    assert_eq!(MotionSettings::full().with_speed_scale(99.0).speed_scale, MAX_MOTION_SPEED_SCALE);
    assert_eq!(MotionSettings::full().with_speed_scale(0.01).speed_scale, MIN_MOTION_SPEED_SCALE);
    assert_eq!(MotionSettings::full().with_speed_scale(f32::NAN).speed_scale, 1.0);

    let display = GdkDisplay::new(":97").unwrap();
    let screen = GdkScreen::new(&display, 0, ":97.0").unwrap();
    let desktop_settings = SettingsRegistry::new().get_for_screen(&screen).unwrap();
    let engine = MotionEngine::new(tuned);
    let _bridge = engine.bind_settings(&desktop_settings);
    assert_eq!(desktop_settings.get(GTK_ENABLE_ANIMATIONS_SETTING).unwrap(), SettingValue::Boolean(true));

    let now_us = Rc::new(Cell::new(0_i64));
    let src_now = now_us.clone();
    let clock = GdkFrameClock::with_source(move || src_now.get());

    let button_ctrl = Rc::new(RefCell::new(ButtonTransitionController::new()));
    button_ctrl.borrow_mut().set_hovered(true, &engine.settings());
    let ctrl_ref = button_ctrl.clone();
    let driver = MotionClockDriver::new(clock.clone(), engine.clone(), move |dt_ms, s| {
        ctrl_ref.borrow_mut().step(dt_ms, s);
        ctrl_ref.borrow().needs_frame()
    });
    driver.start();

    let widget = WidgetState::new();
    let ctx = StyleContext::new(&widget, "button", None, &[], CssState::default()).unwrap();
    ctx.set_frame_clock(Some(&clock));
    ctx.add_provider(std::sync::Arc::new(
        CssStylesheet::parse(
            "button { opacity: 0.2; transition: opacity 200ms linear; } button:hover { opacity: 1.0; }",
            0,
        )
        .unwrap(),
    ));
    let _ = set_motion_settings(tuned);
    let _ = ctx.capture().unwrap();
    ctx.set_state(CssState { hover: true, ..CssState::default() });
    let start_css = ctx.capture().unwrap().computed().opacity;
    assert!((start_css - 0.2).abs() < 1e-4);

    let _ = clock.drive_at(0).unwrap();
    now_us.set(45_000);
    let _ = clock.drive_at(45_000).unwrap();
    assert!(button_ctrl.borrow().pose().hover_factor > 0.2 && button_ctrl.borrow().pose().hover_factor < 0.99);
    let mid_css = ctx.capture().unwrap().computed().opacity;
    assert!((mid_css - 0.56).abs() < 0.05);
    assert!(clock.next_wakeup_us().is_some());

    // Disable motion halfway through: reaches target immediately, stays interactive, stops frame wakeups.
    assert!(engine.set_enabled(false));
    assert!(set_motion_enabled(false));
    assert_eq!(desktop_settings.get(GTK_ENABLE_ANIMATIONS_SETTING).unwrap(), SettingValue::Boolean(false));
    assert_eq!(button_ctrl.borrow().pose().hover_factor, 1.0);
    assert!(!button_ctrl.borrow().needs_frame());
    assert!(!driver.is_active());

    now_us.set(62_000);
    let _ = clock.drive_at(62_000).unwrap();
    assert_eq!(ctx.capture().unwrap().computed().opacity, 1.0);
    assert_eq!(clock.next_wakeup_us(), None);

    button_ctrl.borrow_mut().set_pressed(true, &engine.settings());
    assert_eq!(button_ctrl.borrow().pose().press_factor, 1.0);
    assert!(button_ctrl.borrow_mut().release(&engine.settings()));
    assert_eq!(button_ctrl.borrow().pose().press_factor, 0.0);
    assert_eq!(clock.next_wakeup_us(), None);
}

#[test]
fn fx24_button_rapid_neighbor_reversals_press_drag_away_and_focus_ring() {
    let settings = MotionSettings::full();
    let (normal, hover_c, active_c) = (
        ThemeColor::from_hex(0xf4f4f8),
        ThemeColor::from_hex(0xdce8fa),
        ThemeColor::from_hex(0x0066cc),
    );
    let (mut btn_a, mut btn_b) = (ButtonTransitionController::new(), ButtonTransitionController::new());

    btn_a.set_focused(true);
    assert!(btn_a.pose().focus_ring_visible);

    btn_a.set_hovered(true, &settings);
    btn_a.step(50.0, &settings);
    let a_hover_mid = btn_a.pose().hover_factor;
    btn_a.set_pressed(true, &settings);
    btn_a.step(35.0, &settings);
    let a_press_mid = btn_a.pose().press_factor;
    assert!(a_hover_mid > 0.2 && a_press_mid > 0.2 && a_press_mid < 0.99);

    btn_a.set_hovered(false, &settings);
    btn_b.set_hovered(true, &settings);
    assert!((btn_a.pose().press_factor - a_press_mid).abs() < 1e-5);
    assert!(!btn_a.release(&settings));

    btn_a.step(40.0, &settings);
    btn_b.step(40.0, &settings);
    assert!(btn_a.pose().press_factor < a_press_mid && btn_a.pose().hover_factor < a_hover_mid);
    assert!(btn_b.pose().hover_factor > 0.3);

    btn_a.step(200.0, &settings);
    btn_b.step(200.0, &settings);
    assert_eq!((btn_a.pose().hover_factor, btn_a.pose().press_factor), (0.0, 0.0));
    assert!(!btn_a.needs_frame() && btn_a.pose().focus_ring_visible);
    assert_eq!(btn_b.pose().hover_factor, 1.0);
    assert!(!btn_b.needs_frame());

    let instant = MotionSettings::off();
    btn_b.set_focused(true);
    btn_b.set_pressed(true, &instant);
    assert_eq!(btn_b.pose().resolve_fill(normal, hover_c, active_c), active_c);
    assert!(btn_b.pose().focus_ring_visible && !btn_b.needs_frame());
}

#[test]
fn fx25_sliding_selector_wheel_burst_reversal_keyboard_and_quantization() {
    let settings = MotionSettings::full();
    let mut slider = SlidingSelectorController::new_1d(0, 100.0).with_quantization_step(Some(0.25));

    for idx in 1..=4 {
        slider.retarget_wheel_1d(idx, 100.0, &settings);
        assert!(slider.step(16.0, &settings));
    }
    let pos_before_reverse = slider.position();
    assert!(pos_before_reverse > 0.5 && pos_before_reverse < 4.0 && slider.velocity() > 0.0);
    assert!(((slider.quantized_position() * 4.0).round() - slider.quantized_position() * 4.0).abs() < 1e-5);

    slider.retarget_wheel_1d(1, 100.0, &settings);
    slider.step(16.0, &settings);
    if pos_before_reverse > 1.0 {
        assert!(slider.position() <= pos_before_reverse + 1e-4);
    }

    slider.select_1d(5, 100.0, &settings);
    assert_eq!((slider.committed_index(), slider.target_index()), (5, 5));
    let mut frames = 0;
    while slider.step(16.0, &settings) {
        frames += 1;
        assert!(frames < 60);
    }
    assert_eq!((slider.committed_index(), slider.position(), slider.rect().x, slider.velocity()), (5, 5.0, 500.0, 0.0));
    assert!(!slider.needs_frame() && !slider.step(16.0, &settings));
}

#[test]
fn fx26_window_minimize_restore_interruption_close_override_and_motion_off() {
    let settings = MotionSettings::full();
    let mut win = WindowTransitionController::new();

    let open_pose = win.begin(WindowLifecycleAction::Open, &settings);
    assert_eq!((win.logical_state(), win.is_focused(), win.show_in_taskbar()), (WindowLogicalState::Open, true, true));
    assert!(open_pose.render_surface);
    win.step(200.0, &settings);
    assert_eq!(win.pose(), WindowPresentationPose::OPEN);

    win.begin(WindowLifecycleAction::Minimize, &settings);
    assert_eq!((win.logical_state(), win.is_focused(), win.show_in_taskbar()), (WindowLogicalState::Minimized, false, true));
    win.step(90.0, &settings);
    let mid_min = win.pose();
    assert!(mid_min.opacity > 0.1 && mid_min.opacity < 0.9 && mid_min.render_surface);

    let restore_start = win.begin(WindowLifecycleAction::Restore, &settings);
    assert_eq!((win.logical_state(), win.is_focused()), (WindowLogicalState::Open, true));
    assert!((restore_start.opacity - mid_min.opacity).abs() < 1e-5);
    win.step(50.0, &settings);
    assert!(win.pose().opacity > mid_min.opacity);

    win.begin(WindowLifecycleAction::Close, &settings);
    assert_eq!((win.logical_state(), win.is_focused(), win.show_in_taskbar()), (WindowLogicalState::Closed, false, false));
    win.step(200.0, &settings);
    assert!(!win.pose().render_surface && !win.needs_frame());

    let off = MotionSettings::off();
    assert_eq!(win.begin(WindowLifecycleAction::Open, &off), WindowPresentationPose::OPEN);
    assert!(!win.needs_frame());
    assert_eq!(win.begin(WindowLifecycleAction::Close, &off), WindowPresentationPose::HIDDEN);
    assert!(!win.needs_frame());
}

#[test]
fn fx27_popup_modes_edge_clamping_and_escape_frame_one_cancel() {
    let settings = MotionSettings::full();
    let workarea = PixelRect::new(0, 0, 1920, 1080).unwrap();
    let near_edge = PixelRect::new(1500, 1000, 420, 80).unwrap();
    let mut popup = PopupTransitionController::new(PopupAnchorSide::Bottom)
        .with_mode(PopupTransitionMode::FadeAndSlide)
        .with_slide_distance_px(16.0);

    let pose0 = popup.open(true, &settings);
    assert!(pose0.visible && pose0.holds_input_grab && pose0.opacity == 0.0);
    let clamped = pose0.clamped_bounds(near_edge, workarea);
    assert!(clamped.right() <= workarea.right() && clamped.bottom() <= workarea.bottom());

    let pose1 = popup.step(16.0, &settings);
    assert!(pose1.opacity > 0.0 && pose1.holds_input_grab);
    let cancelled = popup.cancel();
    assert!(!cancelled.holds_input_grab && !cancelled.visible && !popup.is_visible() && !popup.needs_frame());

    popup.open(true, &settings);
    popup.step(200.0, &settings);
    let closing = popup.dismiss(&settings);
    assert!(!closing.holds_input_grab && closing.visible);
    popup.step(200.0, &settings);
    assert!(!popup.is_visible() && !popup.needs_frame());
}

#[test]
fn fx28_thirty_file_transfer_job_glint_stops_on_pause_conflict_reflection_or_motion_off() {
    let (motion_on, effects_on) = (MotionSettings::full(), EffectSettings::full());
    let mut job = ProgressGlintController::new(42, 30, 30_000);

    assert_eq!((job.job_id(), job.total_files()), (42, 30));
    assert!(job.step(120.0, &motion_on, &effects_on) && job.is_glint_active() && job.phase() > 0.0);
    job.advance_bytes(5_000, 5);
    assert_eq!((job.job_id(), job.completed_files(), job.completed_bytes()), (42, 5, 5_000));

    job.set_state(TransferJobState::Paused, &motion_on, &effects_on);
    assert!(!job.needs_frame() && job.glint_intensity() == 0.0 && !job.step(100.0, &motion_on, &effects_on));
    job.set_state(TransferJobState::Conflict, &motion_on, &effects_on);
    assert!(!job.needs_frame());

    job.set_state(TransferJobState::Running, &motion_on, &effects_on);
    assert!(job.step(100.0, &motion_on, &effects_on));
    let phase_frozen = job.phase();

    let no_reflections = effects_on.with_reflections(ReflectionEffect::new(false, 0.85, 1.0));
    assert!(!job.step(100.0, &motion_on, &no_reflections) && !job.needs_frame() && job.phase() == phase_frozen);
    assert!(!job.step(100.0, &MotionSettings::off(), &effects_on) && !job.needs_frame());

    job.advance_bytes(10_000, 10);
    assert_eq!((job.job_id(), job.completed_files(), job.completed_bytes()), (42, 15, 15_000));
    assert!((job.fraction() - 0.5).abs() < 1e-5);

    job.set_state(TransferJobState::Completed, &motion_on, &effects_on);
    assert!(!job.needs_frame() && job.fraction() == 1.0 && job.completed_files() == 30);
}

#[test]
fn fx29_snap_preview_tuning_visual_off_preserves_snapping_and_boundary_cancel() {
    let motion = MotionSettings::full();
    let (left_half, right_half) = (PixelRect::new(0, 0, 960, 1080).unwrap(), PixelRect::new(960, 0, 960, 1080).unwrap());
    let custom_color = ThemeColor::from_hex(0x0e7c86);
    let mut snap = SnapPreviewController::new(custom_color).with_opacity(0.35).with_duration_ms(100.0);

    let p0 = snap.set_target(
        Some(SnapTarget { zone_id: 1, output_id: 0, bounds: left_half, source: SnapInputSource::PointerDrag }),
        &motion,
    );
    assert!(p0.click_through);
    let p_mid = snap.step(50.0, &motion);
    assert!(p_mid.visible && p_mid.opacity > 0.05 && p_mid.opacity < 0.35 && p_mid.color == custom_color);
    let p_end = snap.step(100.0, &motion);
    assert!((p_end.opacity - 0.35).abs() < 1e-4 && p_end.bounds == Some(left_half) && !snap.needs_frame());

    let cancelled = snap.cancel();
    assert!(!cancelled.visible && cancelled.opacity == 0.0 && cancelled.bounds.is_none());
    assert_eq!(snap.commit_placement(), None);

    snap.set_enabled(false, &motion);
    assert_eq!(snap.saved_opacity(), 0.35);
    for (source, rect) in [(SnapInputSource::PointerDrag, left_half), (SnapInputSource::KeyboardShortcut, right_half)] {
        let pose = snap.set_target(Some(SnapTarget { zone_id: 2, output_id: 0, bounds: rect, source }), &motion);
        assert!(!pose.visible && pose.opacity == 0.0 && pose.bounds.is_none() && !snap.needs_frame());
        assert_eq!(snap.active_target().map(|t| t.bounds), Some(rect));
        assert_eq!(snap.commit_placement(), Some(rect));
    }
}
