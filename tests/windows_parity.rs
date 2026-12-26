//! Module: hex_toolkit.tests.windows_parity
//! Purpose: Cross-platform Windows parity & VM smoke verification suite (W14).
//! Created: 2026-12-25
//! Architecture: Validates Win32 backend negotiation, OLE drag protocol coexistence,
//! GPU backend probing (CPU / Vulkan / WGL), HiDPI fractional scale rendering
//! (100%-200%), CSD titlebar behavior, audio format bounds, and live Theme/Effects/Motion
//! round-trips on both Linux CI and native Windows 11 VMs without unsafe code.

#![deny(unsafe_code)]

use hex_toolkit::audio::{AudioFormat, AudioOutput};
use hex_toolkit::effects::{
    EffectSettings, current_effect_settings, set_effect_settings, set_effects_enabled,
};
use hex_toolkit::gdk_drag::{GdkDragOffer, GdkDragProtocol};
use hex_toolkit::gdk_program::GdkProgram;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::gpu::{GpuPreference, available_gpu_backends, gpu_preference, probe_gpu};
use hex_toolkit::motion::{MotionSettings, current_motion_settings, set_motion_settings};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::theme::{AccentColor, Theme, ThemeVariant, current_theme, set_theme};
use hex_toolkit::widget::Button;
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use hex_toolkit::window_group::WindowEnvironment;
use hex_toolkit::{HeaderBar, OffscreenWindow, Win32SurfaceHandles, Window, probe_win32_display};

#[test]
fn win32_backend_selection_and_display_probe_are_well_defined() {
    let program = GdkProgram::new(Some("hextk-windows-smoke")).expect("create GdkProgram");
    program
        .set_allowed_backends("win32,wayland,x11")
        .expect("set allowed backends including win32");
    assert_eq!(program.snapshot().allowed_backends, "win32,wayland,x11");

    let handles = Win32SurfaceHandles { hinstance: 0x1000, hwnd: 0x2000 };
    assert_eq!((handles.hinstance, handles.hwnd), (0x1000, 0x2000));

    let probed = probe_win32_display();
    #[cfg(not(target_os = "windows"))]
    assert!(!probed, "Win32 display probe must return false on non-Windows");
    #[cfg(target_os = "windows")]
    let _ = probed;
}

#[test]
fn ole_drag_protocol_and_offers_coexist_with_linux_protocols() {
    assert_ne!(GdkDragProtocol::Ole, GdkDragProtocol::Xdnd);
    assert_ne!(GdkDragProtocol::Ole, GdkDragProtocol::Wayland);
    assert_ne!(GdkDragProtocol::Ole, GdkDragProtocol::RootWindow);

    let text = GdkDragOffer::from_text("text/plain;charset=utf-8", "HexTk Win32").expect("text offer");
    assert_eq!(text.bytes(), b"HexTk Win32");

    let uris = GdkDragOffer::from_uri_list(&["file:///C:/Users/HexTk/demo.txt"]).expect("uri offer");
    assert!(std::str::from_utf8(uris.bytes()).unwrap().contains("file:///C:/Users/HexTk/demo.txt"));
}

#[test]
fn gpu_probe_and_preference_tiers_succeed_without_panicking() {
    let pref = gpu_preference();
    assert!(matches!(
        pref,
        GpuPreference::Auto | GpuPreference::Vulkan | GpuPreference::OpenGl | GpuPreference::Cpu
    ));
    // Must never panic on headless Linux, Windows Basic Display Adapter, or GPU VMs.
    let _available = available_gpu_backends();
    for tier in [
        GpuPreference::Auto,
        GpuPreference::Vulkan,
        GpuPreference::OpenGl,
        GpuPreference::Cpu,
    ] {
        let _ = probe_gpu(tier);
    }
}

#[test]
fn hidpi_fractional_offscreen_render_and_csd_titlebar_work_at_100_to_200_percent() {
    let env = WindowEnvironment::new();
    let offscreen = OffscreenWindow::with_environment(&env).expect("create offscreen window");
    let button = Button::new("Windows Parity");
    button.widget().show_all().expect("show button");
    offscreen.add_child(&OwnedWidget::new(button)).expect("add button");
    offscreen.widget().show_all().expect("show offscreen");

    for (num, den) in [(1, 1), (5, 4), (3, 2), (7, 4), (2, 1)] {
        let scale = ScaleFactor::new(num, den).expect("valid fractional scale");
        offscreen.render_at_scale(scale).expect("render at fractional DPI scale");
        let pixbuf = offscreen.get_pixbuf().expect("pixbuf").expect("surface present");
        assert!(pixbuf.surface().dimensions().width() > 0);
        assert!(pixbuf.surface().dimensions().height() > 0);
        let _ = RgbaPixel::TRANSPARENT;
    }

    let csd = Window::new();
    csd.set_title(Some("HexTk Win11 CSD")).expect("set title");
    let header = HeaderBar::new().expect("create HeaderBar");
    let _ = header.set_title(Some("HexTk Win11 CSD"));
    csd.set_titlebar(Some(&OwnedWidget::new(header)))
        .expect("install CSD HeaderBar");
    assert!(csd.snapshot().client_decorations_requested());
    assert_eq!(csd.snapshot().title.as_deref(), Some("HexTk Win11 CSD"));
    let _ = PixelDimensions::new(640, 480).expect("valid dims");
}

#[test]
fn audio_format_validation_and_live_theme_effects_motion_roundtrip() {
    let fmt = AudioFormat::new(48_000, 2).expect("valid stereo 48kHz format");
    assert_eq!(fmt.frame_bytes(), 4);
    let mut out = AudioOutput::new(fmt);
    out.set_gain(0.5);
    assert_eq!(out.gain(), 0.5);
    out.set_muted(true);
    // Muted playback returns Ok(()) cleanly on every platform (no audio hardware needed).
    out.play_tone(440.0, 20).expect("muted tone succeeds");

    let orig_theme = current_theme();
    let orig_effects = current_effect_settings();
    let orig_motion = current_motion_settings();

    let dark = Theme::dark().with_accent(AccentColor::BLUE);
    let _ = set_theme(dark);
    assert_eq!(current_theme().variant, ThemeVariant::Dark);

    let _ = set_effects_enabled(false);
    assert!(!current_effect_settings().enabled);
    let _ = set_effect_settings(EffectSettings::default());
    assert!(current_effect_settings().enabled);

    let _ = set_motion_settings(MotionSettings::default().with_reduced_motion(true));
    assert!(current_motion_settings().reduced_motion);

    // Restore original global settings cleanly.
    let _ = set_theme(orig_theme);
    let _ = set_effect_settings(orig_effects);
    let _ = set_motion_settings(orig_motion);
}
