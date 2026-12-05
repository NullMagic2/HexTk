//! Module: hex_toolkit.tests.verify_gtk.s05.gl
//! Purpose: Sweep the GtkGLArea constructor and boolean getters at their guarded inputs (wrong
//! typed generic writes, read-only context writes, use-es on a realized area) in every phase,
//! against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/gl5.out (V/probes/gtk3-s05/gl5.c, Mesa llvmpipe in a
//! sandbox without /dev/dri). The runner selects Mesa's software rasterizer and the test asserts
//! that no /dev/dri descriptor is open after realizing. HexTk's typed generic write cannot carry a
//! string, so GLib's refused string GValue is GlAreaValue::Context on a boolean property.

use crate::fixture::on_scenario_stack;
use crate::gtk_s04_support::{Closer, KEY_FIELDS, Rows};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_gl::{GdkGlError, GdkGlSession};
use hex_toolkit::gl_area::{GlArea, GlAreaError, GlAreaProperty, GlAreaValue};
use hex_toolkit::widget_object::OwnedWidget;
use std::time::Duration;

const TABLE: &str = include_str!("probes/gl5.out");
const SETTLE: Duration = Duration::from_millis(300);
const BOOLEANS: [GlAreaProperty; 5] = [
    GlAreaProperty::AutoRender,
    GlAreaProperty::HasAlpha,
    GlAreaProperty::HasDepthBuffer,
    GlAreaProperty::HasStencilBuffer,
    GlAreaProperty::UseEs,
];
/// GTK 3.24.52 aborts constructing an area once the default display is closed (no style
/// context without a display); HexTk refuses the GL session of a closed display instead.
const CLOSED_NEW: &str = "refused";
/// GTK's destroyed area takes set_use_es; terminal destroy refuses it (last state kept).
const DESTROYED_USE_ES: &str = "1 0 0 0 0 null";

fn assert_no_gpu_node() {
    for entry in std::fs::read_dir("/proc/self/fd")
        .expect("fd table")
        .flatten()
    {
        if let Ok(target) = std::fs::read_link(entry.path()) {
            assert!(
                !target.starts_with("/dev/dri"),
                "GPU node open: {}",
                target.display()
            );
        }
    }
}

fn state_of(area: &GlArea) -> String {
    format!(
        "{} {} {} {} {} {}",
        u8::from(area.get_auto_render()),
        u8::from(area.get_has_alpha()),
        u8::from(area.get_has_depth_buffer()),
        u8::from(area.get_has_stencil_buffer()),
        u8::from(area.get_use_es()),
        if area.get_context().is_some() {
            "context"
        } else {
            "null"
        }
    )
}

#[test]
fn gl_area_constructor_and_getters_keep_their_values_through_refused_writes_in_every_phase() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let closer = Closer::new(&scene);
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("GLArea guarded inputs");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let environment = scene.runtime().window_environment();
        let services = environment.native_services().expect("scene services");
        let display = services.displays.get_default_display().expect("display");
        let session = || GdkGlSession::new(&display.identity()).unwrap();
        let fresh = GlArea::new(session()).unwrap();
        rows.check("new", "display", "new", state_of(&fresh));
        for phase in Phase::ALL {
            let p = phase.label();
            let area = GlArea::new(session()).unwrap();
            let placed = scene.place(&OwnedWidget::new(area.clone()), phase);
            if phase != Phase::Unrealized {
                scene.settle_for(SETTLE);
                assert_no_gpu_node();
            }
            rows.check("gl", p, "initial", state_of(&area));
            for property in BOOLEANS {
                let refused = area.set_property(property, GlAreaValue::Context(None));
                assert!(
                    matches!(refused, Err(GlAreaError::InvalidProperty)),
                    "{p}: a non-boolean write to {} is refused",
                    property.name()
                );
                let step = format!("wrong type {}", property.name());
                rows.check("gl", p, &step, state_of(&area));
            }
            let refused = area.set_property(GlAreaProperty::Context, GlAreaValue::Context(None));
            assert!(refused.is_err(), "{p}: context is read-only");
            rows.check("gl", p, "write context", state_of(&area));
            let result = area.set_use_es(true);
            match phase {
                Phase::Destroyed => {
                    rows.check_named(
                        "gl",
                        p,
                        "set_use_es true",
                        &state_of(&area),
                        DESTROYED_USE_ES,
                    );
                }
                Phase::Mapped | Phase::Hidden => {
                    assert!(
                        matches!(result, Err(GlAreaError::AlreadyRealized)),
                        "{p}: {result:?}"
                    );
                    rows.check("gl", p, "set_use_es true", state_of(&area));
                }
                _ => rows.check("gl", p, "set_use_es true", state_of(&area)),
            }
            drop(placed);
        }
        display.close();
        let closed = match GdkGlSession::new(&display.identity()) {
            Err(GdkGlError::DisplayClosed) => CLOSED_NEW,
            Err(_) => "error",
            Ok(_) => "session",
        };
        rows.check_named("new", "closed", "new", closed, CLOSED_NEW);
        drop(closer);
        sweep.finish();
    });
}
