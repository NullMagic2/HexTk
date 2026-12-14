//! Module: hex_toolkit::gpu::scene
//! Purpose: Lightweight physical-pixel 2D draw list recorded by `WidgetDrawContext` and executed
//! directly on the GPU (SDF rounded-rect/rect shader + persistent glyph atlas + image quads),
//! with seamless fallback to CPU rasterization when GPU acceleration is unavailable.

use crate::geometry::PixelRect;
use crate::surface::RgbaPixel;
use std::rc::Rc;

/// Physical-pixel 2D primitive executed by the hardware GPU widget renderer.
#[derive(Clone, Debug)]
pub enum GpuDrawOp {
    /// Solid axis-aligned rectangle already clipped to physical viewport bounds.
    FillRect {
        rect: PixelRect,
        color: RgbaPixel,
    },
    /// Analytical anti-aliased rounded rectangle with optional uniform border.
    RoundedBox {
        rect: PixelRect,
        clip: PixelRect,
        /// Corner radii in physical pixels: `[top_left, top_right, bottom_right, bottom_left]`.
        radii: [f32; 4],
        fill: RgbaPixel,
        border_width: f32,
        border_color: RgbaPixel,
    },
    /// Anti-aliased grayscale glyph mask quad composited from the persistent GPU glyph atlas.
    GlyphQuad {
        key: u64,
        rect: PixelRect,
        clip: PixelRect,
        color: RgbaPixel,
        mask_w: u32,
        mask_h: u32,
        coverage: Rc<[u8]>,
    },
    /// General RGBA image quad (icons, TextView raster rows, or complex vector fallbacks).
    ImageQuad {
        rect: PixelRect,
        clip: PixelRect,
        src_w: u32,
        src_h: u32,
        pixels: Vec<RgbaPixel>,
    },
}

/// Per-frame GPU 2D command list for a single native window paint pass.
#[derive(Clone, Debug)]
pub struct GpuDrawList {
    pub width: u32,
    pub height: u32,
    pub clip: PixelRect,
    pub clear_clip: bool,
    pub ops: Vec<GpuDrawOp>,
}

impl GpuDrawList {
    pub fn new(width: u32, height: u32, clip: PixelRect) -> Self {
        Self {
            width,
            height,
            clip,
            clear_clip: true,
            ops: Vec::with_capacity(128),
        }
    }

    pub fn push(&mut self, op: GpuDrawOp) {
        self.ops.push(op);
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::CssProvider;
    use crate::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType, GDK_BUTTON_PRIMARY};
    use crate::gdk_window::GdkGravity;
    use crate::geometry::PixelDimensions;
    use crate::menu::{Menu, MenuEnvironment, MenuItem};
    use crate::scaling::ScaleFactor;
    use crate::surface::CpuSurface;
    use crate::widget::{WidgetDrawContext, WidgetStateFlags};
    use crate::widget_object::WidgetObject;
    use crate::window_group::WindowEnvironment;
    use crate::{
        BoxOrientation, Button, CheckButton, Entry, Label, OffscreenWindow, OwnedWidget,
        RadioButton, WidgetBox, Window,
    };
    use std::cell::{Cell, RefCell};

    #[test]
    fn gpu_draw_list_accelerates_standard_widgets() {
        let env = WindowEnvironment::new();
        let provider = CssProvider::new();
        provider
            .load_from_data(
                "button { background-color: #ffffff; border: 1px solid #c8c8c8; border-radius: 6px; padding: 4px 8px; }
                 button:hover { background-color: #e5f1fb; border-color: #0078d4; }
                 entry { background-color: #ffffff; border: 1px solid #c8c8c8; }",
                600,
            )
            .unwrap();
        let win = OffscreenWindow::with_environment(&env).unwrap();
        win.window()
            .widget()
            .get_style_context()
            .unwrap()
            .add_provider(provider.stylesheet());

        let root = WidgetBox::new(BoxOrientation::Vertical, 6);
        let btn = Button::new("Apply");
        let chk = CheckButton::new_with_label("Enable GPU");
        let r1 = RadioButton::new_with_label(None, "Vulkan/GL").unwrap();
        let entry = Entry::new("hello").unwrap();
        let lbl = Label::new("Settings");
        let sheet = provider.stylesheet();
        btn.widget()
            .get_style_context()
            .unwrap()
            .add_provider(sheet.clone());
        entry
            .widget()
            .get_style_context()
            .unwrap()
            .add_provider(sheet);
        for w in [
            OwnedWidget::new(btn.clone()),
            OwnedWidget::new(chk),
            OwnedWidget::new(r1),
            OwnedWidget::new(entry),
            OwnedWidget::new(lbl),
        ] {
            w.widget_state().show().unwrap();
            root.pack_start(w, false, true, 0).unwrap();
        }
        root.widget().show_all().unwrap();
        win.add_child(&OwnedWidget::new(root)).unwrap();
        let dims = PixelDimensions::new(400, 260).unwrap();
        let scale = ScaleFactor::new(2, 1).unwrap();
        win.render_at_scale(scale).unwrap();
        win.render_at_size(dims).unwrap();

        // Hover button -> must set PRELIGHT uniformly.
        btn.pointer_inside(true).unwrap();
        assert!(btn.widget().get_state_flags().contains(WidgetStateFlags::PRELIGHT));

        let phys = PixelDimensions::new(800, 520).unwrap();
        let target = Rc::new(RefCell::new(
            CpuSurface::new(phys, RgbaPixel::TRANSPARENT).unwrap(),
        ));
        let list = Rc::new(RefCell::new(GpuDrawList::new(800, 520, phys.bounds())));
        let ctx = WidgetDrawContext::new(target, dims.bounds())
            .with_scale(scale)
            .unwrap()
            .with_direct_surface(true)
            .with_gpu_list(list.clone());
        win.widget().draw(&ctx).unwrap();

        let ops = &list.borrow().ops;
        let rounded = ops.iter().filter(|op| matches!(op, GpuDrawOp::RoundedBox { .. })).count();
        let rects = ops.iter().filter(|op| matches!(op, GpuDrawOp::FillRect { .. })).count();
        let glyphs = ops.iter().filter(|op| matches!(op, GpuDrawOp::GlyphQuad { .. })).count();
        let images = ops.iter().filter(|op| matches!(op, GpuDrawOp::ImageQuad { .. })).count();
        assert!(rounded >= 1, "rounded button must emit GPU SDF RoundedBox op");
        assert!(rects >= 1, "entry/chrome must emit GPU FillRect op");
        assert!(glyphs >= 10, "labels/buttons/entry must emit GPU GlyphQuad ops, got {glyphs}");
        assert_eq!(images, 0, "standard widgets should not fall back to CPU ImageQuad");
    }

    #[test]
    fn focus_gates_button_triggers_and_clears_hover_on_backdrop() {
        let win = Window::new();
        let btn = Button::new("Action");
        let clicks = Rc::new(Cell::new(0usize));
        let counter = clicks.clone();
        btn.connect_clicked(move |_| counter.set(counter.get() + 1))
            .unwrap();
        win.add_child(&OwnedWidget::new(btn.clone())).unwrap();
        win.widget().show_all().unwrap();

        // Hover works while focused.
        let mut enter = GdkEvent::new(GdkEventType::EnterNotify);
        enter
            .set_payload(GdkEventPayload::Crossing {
                pointer: Default::default(),
                subwindow: None,
                mode: 0,
                detail: 0,
                focus: true,
            })
            .unwrap();
        let _ = btn.widget().emit_event(&enter, true);
        assert!(btn.widget().get_state_flags().contains(WidgetStateFlags::PRELIGHT));

        // Window loses focus (BACKDROP) -> hover clears immediately and new clicks/hovers are ignored.
        win.widget()
            .set_state_flags(WidgetStateFlags::BACKDROP, false)
            .unwrap();
        assert!(!btn.widget().get_state_flags().contains(WidgetStateFlags::PRELIGHT));

        let _ = btn.widget().emit_event(&enter, true);
        assert!(!btn.widget().get_state_flags().contains(WidgetStateFlags::PRELIGHT));

        let mut press = GdkEvent::new(GdkEventType::ButtonPress);
        press
            .set_payload(GdkEventPayload::Button {
                pointer: Default::default(),
                button: GDK_BUTTON_PRIMARY,
            })
            .unwrap();
        let _ = btn.widget().emit_event(&press, true);
        let mut release = GdkEvent::new(GdkEventType::ButtonRelease);
        release
            .set_payload(GdkEventPayload::Button {
                pointer: Default::default(),
                button: GDK_BUTTON_PRIMARY,
            })
            .unwrap();
        let _ = btn.widget().emit_event(&release, true);
        assert_eq!(clicks.get(), 0, "button must not click while window is unfocused");
    }

    #[test]
    fn menu_dismisses_on_blur_and_switches_on_sibling_hover() {
        let env = WindowEnvironment::new();
        let menv = MenuEnvironment::default();
        let win = Window::with_environment(&env).unwrap();
        let bar = WidgetBox::new(BoxOrientation::Horizontal, 2);
        let b_file = Button::new("File");
        let b_edit = Button::new("Edit");
        let m_file = Menu::new(&menv).unwrap();
        let m_edit = Menu::new(&menv).unwrap();
        m_file
            .shell()
            .append(&MenuItem::new_with_label("New").unwrap())
            .unwrap();
        m_edit
            .shell()
            .append(&MenuItem::new_with_label("Undo").unwrap())
            .unwrap();
        m_file.attach_to_widget(&b_file.widget(), None).unwrap();
        m_edit.attach_to_widget(&b_edit.widget(), None).unwrap();
        bar.pack_start(OwnedWidget::new(b_file.clone()), false, true, 0)
            .unwrap();
        bar.pack_start(OwnedWidget::new(b_edit.clone()), false, true, 0)
            .unwrap();
        win.add_child(&OwnedWidget::new(bar)).unwrap();
        win.widget().show_all().unwrap();
        m_file.widget().show_all().unwrap();
        m_edit.widget().show_all().unwrap();

        // Simulate File menu open and anchored to File button (headless, no X11 display).
        m_file.shell().select_first(false).unwrap();
        win.set_active_widget_menu(Some(crate::window::ActiveWidgetMenu {
            menu: m_file.downgrade(),
            anchor: b_file.widget().downgrade(),
            widget_anchor: GdkGravity::SouthWest,
            menu_anchor: GdkGravity::NorthWest,
        }));
        assert!(m_file.shell().is_active());
        assert!(!m_edit.shell().is_active());

        let runtime = crate::context::EventRuntime::new(crate::context::MainContext::new());
        // Hovering the same anchor does not switch.
        assert!(!runtime
            .try_switch_sibling_widget_menu(&b_file.widget())
            .unwrap());
        assert!(m_file.shell().is_active());

        // Hovering sibling Edit button triggers switch and deactivates File menu.
        assert!(runtime
            .try_switch_sibling_widget_menu(&b_edit.widget())
            .unwrap());
        assert!(!m_file.shell().is_active());

        // Simulate Edit menu now active and anchored to Edit button.
        m_edit.shell().select_first(false).unwrap();
        win.set_active_widget_menu(Some(crate::window::ActiveWidgetMenu {
            menu: m_edit.downgrade(),
            anchor: b_edit.widget().downgrade(),
            widget_anchor: GdkGravity::SouthWest,
            menu_anchor: GdkGravity::NorthWest,
        }));
        assert!(m_edit.shell().is_active());

        // Window loses focus -> active Edit menu dismisses immediately and hover-switch is gated.
        win.observe_wm_focus_state_for_test(false);
        assert!(!win.is_focused_for_input());
        assert!(!m_edit.shell().is_active());
        assert!(win.active_widget_menu().is_none());
        assert!(!runtime
            .try_switch_sibling_widget_menu(&b_file.widget())
            .unwrap());
    }

    #[test]
    fn programmatic_gpu_preference_api() {
        use crate::gpu::{
            available_gpu_backends, gpu_preference, reset_gpu_preference, set_gpu_preference,
            GpuBackendKind, GpuPreference,
        };

        // String parsing & formatting cover Auto/GPU, Vulkan, OpenGL, and CPU.
        assert_eq!("auto".parse::<GpuPreference>().unwrap(), GpuPreference::Auto);
        assert_eq!("gpu".parse::<GpuPreference>().unwrap(), GpuPreference::Auto);
        assert_eq!(
            "vulkan".parse::<GpuPreference>().unwrap(),
            GpuPreference::Vulkan
        );
        assert_eq!(
            "opengl".parse::<GpuPreference>().unwrap(),
            GpuPreference::OpenGl
        );
        assert_eq!("gl".parse::<GpuPreference>().unwrap(), GpuPreference::OpenGl);
        assert_eq!("cpu".parse::<GpuPreference>().unwrap(), GpuPreference::Cpu);
        assert!("bogus".parse::<GpuPreference>().is_err());
        assert_eq!(GpuPreference::Vulkan.to_string(), "vulkan");
        assert_eq!(GpuBackendKind::OpenGl.to_string(), "opengl");
        assert_eq!(GpuBackendKind::Cpu.as_str(), "cpu");

        // Process-wide preference changes immediately and propagates to windows without overrides.
        let win_a = Window::new();
        let win_b = Window::new();
        set_gpu_preference(GpuPreference::Vulkan);
        assert_eq!(gpu_preference(), GpuPreference::Vulkan);
        assert_eq!(win_a.gpu_preference(), GpuPreference::Vulkan);
        assert_eq!(win_b.gpu_preference(), GpuPreference::Vulkan);

        // Per-window override is independent of global changes.
        win_b.set_gpu_preference(Some(GpuPreference::Cpu));
        assert_eq!(win_b.gpu_preference_override(), Some(GpuPreference::Cpu));
        assert_eq!(win_b.gpu_preference(), GpuPreference::Cpu);
        set_gpu_preference(GpuPreference::OpenGl);
        assert_eq!(gpu_preference(), GpuPreference::OpenGl);
        assert_eq!(win_a.gpu_preference(), GpuPreference::OpenGl);
        assert_eq!(win_b.gpu_preference(), GpuPreference::Cpu);

        // Clearing per-window override inherits global preference again.
        win_b.set_gpu_preference(None);
        assert_eq!(win_b.gpu_preference_override(), None);
        assert_eq!(win_b.gpu_preference(), GpuPreference::OpenGl);

        // Headless window reports Cpu active backend and no hardware device info.
        assert_eq!(win_a.active_gpu_backend(), GpuBackendKind::Cpu);
        assert!(win_a.gpu_device_info().is_none());

        // Probing available backends never panics.
        let _backends = available_gpu_backends();

        // Restore clean default state for other tests.
        reset_gpu_preference();
    }
}
