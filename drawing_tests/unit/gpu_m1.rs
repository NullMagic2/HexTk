use super::*;
use crate::geometry::PixelRect;

#[test]
fn m1_software_driver_rejection_and_auto_probe() {
    for name in [
        "llvmpipe (LLVM 19.1.1, 256 bits)",
        "lavapipe",
        "Google SwiftShader",
        "softpipe",
        "Mesa swrast",
        "Generic Software Rasterizer",
        "Microsoft Basic Render Driver",
    ] {
        assert!(
            is_software_driver_name(name),
            "expected '{name}' to be classified as software rasterizer"
        );
        let vk_info = GpuDeviceInfo {
            backend: GpuBackendKind::Vulkan,
            name: name.to_owned(),
            hardware: true, // Even if a buggy driver claims hardware, is_hardware() rejects it.
        };
        assert!(!vk_info.is_hardware());
        let gl_info = GpuDeviceInfo {
            backend: GpuBackendKind::OpenGl,
            name: name.to_owned(),
            hardware: false,
        };
        assert!(!gl_info.is_hardware());
        assert_eq!(select_auto_probe(Some(vk_info), Some(gl_info)), None);
    }

    let hw_vk = GpuDeviceInfo {
        backend: GpuBackendKind::Vulkan,
        name: "AMD Radeon RX 7800 XT (RADV NAVI32)".to_owned(),
        hardware: true,
    };
    let hw_gl = GpuDeviceInfo {
        backend: GpuBackendKind::OpenGl,
        name: "Mesa Intel(R) Iris(R) Xe Graphics".to_owned(),
        hardware: true,
    };
    let sw_vk = GpuDeviceInfo {
        backend: GpuBackendKind::Vulkan,
        name: "llvmpipe (LLVM 19.1.1, 256 bits)".to_owned(),
        hardware: false,
    };
    assert!(hw_vk.is_hardware());
    assert!(hw_gl.is_hardware());
    // Auto prefers hardware Vulkan, falls back to hardware OpenGL when Vulkan is software,
    // and falls back cleanly to None (CPU) when neither is real hardware.
    assert_eq!(
        select_auto_probe(Some(hw_vk.clone()), Some(hw_gl.clone())),
        Some(hw_vk)
    );
    assert_eq!(select_auto_probe(Some(sw_vk), Some(hw_gl.clone())), Some(hw_gl));
    assert_eq!(select_auto_probe(None, None), None);
}

#[test]
fn m1_hardware_acceleration_toggle_and_window_diagnostics() {
    use crate::entry::Entry;
    use crate::widget_object::OwnedWidget;
    use crate::window::{Window, WindowDefaultSize};

    reset_gpu_preference();
    let epoch_before = gpu_preference_epoch();

    let win = Window::new();
    win.set_default_size(640, 480);
    let entry = Entry::new("hello hextk").expect("entry");
    entry.widget().show().expect("show entry");
    let owned = OwnedWidget::new(entry.clone());
    win.set_child(Some(&owned)).expect("set_child");
    win.set_focus(Some(&owned)).expect("set_focus");

    set_hardware_acceleration(false);
    assert!(!hardware_acceleration());
    assert_eq!(gpu_preference(), GpuPreference::Cpu);
    assert!(gpu_preference_epoch() > epoch_before);
    assert_eq!(
        win.renderer_diagnostics(),
        RendererDiagnostics {
            requested: GpuPreference::Cpu,
            active: GpuBackendKind::Cpu,
            hardware_accelerated: false,
            device_name: None,
            fallback_reason: None,
        }
    );

    let epoch_cpu = gpu_preference_epoch();
    set_hardware_acceleration(true);
    assert!(hardware_acceleration());
    assert_eq!(gpu_preference(), GpuPreference::Auto);
    assert!(gpu_preference_epoch() > epoch_cpu);

    let diag = win.renderer_diagnostics();
    assert_eq!(diag.requested, GpuPreference::Auto);
    assert_eq!(diag.active, GpuBackendKind::Cpu);
    assert!(!diag.hardware_accelerated);
    assert!(diag.device_name.is_none());
    assert!(
        diag.fallback_reason.is_some(),
        "fallback_reason must explain why CPU is active when Auto was requested"
    );

    // Live toggle preserves widget text, focus, and window geometry.
    assert_eq!(entry.get_text().expect("get_text"), "hello hextk");
    assert!(
        win.get_focus()
            .is_some_and(|w| w.widget_state().shares_state_with(&entry.widget()))
    );
    assert_eq!(
        win.default_size(),
        WindowDefaultSize {
            width: 640,
            height: 480,
        }
    );

    // Per-window CPU override produces no fallback_reason even while global is Auto.
    win.set_gpu_preference(Some(GpuPreference::Cpu));
    let override_diag = win.renderer_diagnostics();
    assert_eq!(override_diag.requested, GpuPreference::Cpu);
    assert_eq!(override_diag.active, GpuBackendKind::Cpu);
    assert_eq!(override_diag.fallback_reason, None);

    reset_gpu_preference();
}

#[test]
fn m1_partial_damage_region_clamping() {
    let sub = PixelRect::new(10, 20, 40, 30).unwrap();
    // Uninitialized backing always performs a full upload (None).
    assert_eq!(clamp_dirty_region(800, 600, Some(sub), false), None);
    // Initialized backing clamps sub-rect cleanly.
    assert_eq!(
        clamp_dirty_region(800, 600, Some(sub), true),
        Some((10, 20, 40, 30))
    );
    // Full-frame dirty rect collapses to full upload (None).
    let full = PixelRect::new(0, 0, 800, 600).unwrap();
    assert_eq!(clamp_dirty_region(800, 600, Some(full), true), None);
    // Out-of-bounds partial rect is clamped to intersection.
    let edge = PixelRect::new(790, 580, 50, 50).unwrap();
    assert_eq!(
        clamp_dirty_region(800, 600, Some(edge), true),
        Some((790, 580, 10, 20))
    );
}
