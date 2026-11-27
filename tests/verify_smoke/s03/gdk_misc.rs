//! Module: hex_toolkit.tests.verify_smoke.s03.gdk_misc
//! Purpose: Smoke FrameTimings, Atom, Color, Rectangle, DrawingContext, DragContext, GLContext
//! and GLArea.
//! Created: 2026-11-16
//! Architecture: Value types run without a display; frame timings come from a frame clock with
//! an explicit microsecond source. Drawing and drag contexts use a mapped toplevel of the shared
//! Xvfb fixture. GL objects use the system EGL driver when present and otherwise must refuse
//! cleanly, so either outcome passes while the shared contract holds.

use crate::fixture::{NATIVE_TIMEOUT, NativeFixture, bind_text_services, on_scenario_stack};
use hex_toolkit::frame_pacing::{GdkFrameClock, GdkFramePhase, GdkFramePhases};
use hex_toolkit::gdk_desktop::GDK_CURRENT_TIME;
use hex_toolkit::gdk_drag::{GdkDragCancelReason, GdkDragContext, GdkDragPhase};
use hex_toolkit::gdk_gl::{GdkGlContextProperty, GdkGlContextValue, GdkGlError, GdkGlSession};
use hex_toolkit::gdk_values::{GdkAtomTable, GdkColor};
use hex_toolkit::gdk_window::GdkWindow;
use hex_toolkit::geometry::{GdkRectangle, PixelRect};
use hex_toolkit::gl_area::{GlArea, GlAreaProperty, GlAreaValue};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;

const FRAME_TIME_US: i64 = 1_000;
const PREDICTED_US: i64 = 17_000;
const PRESENTED_US: i64 = 16_500;
const REFRESH_US: i64 = 16_667;
const ATOM_NAME: &str = "SMOKE_ATOM";
const PAINT_RECT: (i64, i64, u32, u32) = (0, 0, 8, 6);
const OTHER_PIXEL: u32 = 9;
const COLOR_HASH_GREEN_SHIFT: u32 = 11;
const COLOR_HASH_BLUE_SHIFT: u32 = 22;
const COLOR_HASH_BLUE_WRAP: u32 = 6;
const RECT_SIDE: i32 = 10;
const RECT_OFFSET: i32 = 5;
const HOTSPOT: (i16, i16) = (2, 3);
const AREA_GL_VERSION: (i32, i32) = (3, 3);
const DESKTOP_GL_MINIMUM: (i32, i32) = (3, 2);
const ES_GL_MINIMUM: (i32, i32) = (2, 0);

fn run<T>(fixture: &NativeFixture, future: impl Future<Output = T>) -> T {
    fixture
        .context
        .wait_future(future, NATIVE_TIMEOUT)
        .expect("native request finishes in time")
}

fn mapped_toplevel(fixture: &NativeFixture) -> hex_toolkit::Window {
    let window = fixture.window();
    let widget = window.widget();
    widget.show().unwrap();
    assert!(fixture.pump_until(|| widget.get_mapped()), "toplevel maps");
    let native = widget.get_window().expect("toplevel window");
    assert!(
        fixture.pump_until(|| native.is_logically_viewable().unwrap_or(false)),
        "toplevel becomes viewable"
    );
    window
}

fn same_window(first: &GdkWindow, second: &GdkWindow) -> bool {
    first.native_window().id() == second.native_window().id()
}

/// GL is available when the driver realizes a context; otherwise the refusal must be one of
/// the driver errors, never a panic or a fabricated context.
fn refuses_cleanly(error: &GdkGlError) -> bool {
    matches!(
        error,
        GdkGlError::UnsupportedPlatform
            | GdkGlError::Unavailable(_)
            | GdkGlError::MissingProcedure(_)
            | GdkGlError::UnsupportedCapability(_)
            | GdkGlError::Native { .. }
    )
}

#[test]
fn frame_timings_follow_the_frame_clock() {
    let now = Rc::new(Cell::new(FRAME_TIME_US));
    let source = now.clone();
    let clock = GdkFrameClock::with_source(move || source.get());
    assert!(clock.get_current_timings().is_none(), "no frame yet");
    clock
        .request_phase(GdkFramePhases::phase(GdkFramePhase::Paint))
        .unwrap();
    assert!(clock.drive_at(FRAME_TIME_US).unwrap());
    let timings = clock.get_current_timings().expect("the frame has timings");
    assert_eq!(timings.get_frame_counter(), 0);
    assert_eq!(timings.get_frame_time(), FRAME_TIME_US);
    assert!(!timings.get_complete());
    assert_eq!(
        timings.get_presentation_time(),
        0,
        "unknown until presented"
    );
    assert_eq!(timings.get_refresh_interval(), 0);
    assert!(clock.get_timings(timings.get_frame_counter() + 1).is_none());

    clock.set_prediction(&timings, PREDICTED_US).unwrap();
    assert_eq!(timings.get_predicted_presentation_time(), PREDICTED_US);
    clock
        .observe_presentation(&timings, PRESENTED_US, REFRESH_US, true)
        .unwrap();
    assert!(timings.get_complete());
    assert_eq!(timings.get_presentation_time(), PRESENTED_US);
    assert_eq!(timings.get_refresh_interval(), REFRESH_US);
    assert!(
        clock.set_prediction(&timings, PREDICTED_US + 1).is_err(),
        "complete timings are frozen"
    );
    assert!(clock.set_prediction(&timings, -1).is_err());
    let held = timings.ref_timings();
    assert_eq!(held.get_frame_counter(), timings.get_frame_counter());
    held.unref();
    assert!(timings.get_complete(), "unref leaves the shared record");
}

#[test]
fn atoms_colors_and_rectangles() {
    let mut table = GdkAtomTable::new();
    let atom = table.intern(ATOM_NAME, false).unwrap();
    assert_eq!(atom.name(), ATOM_NAME);
    assert_eq!(
        table.intern(ATOM_NAME, true).unwrap(),
        atom,
        "interned once"
    );
    let static_atom = table.intern("SMOKE_STATIC", false).unwrap();
    assert_ne!(static_atom, atom);
    assert!(table.intern("bad\0name", false).is_err());

    let red = GdkColor::parse("red").unwrap();
    assert_eq!((red.red, red.green, red.blue), (u16::MAX, 0, 0));
    let short = GdkColor::parse("#fff").unwrap();
    assert_eq!(
        (short.red, short.green, short.blue),
        (u16::MAX, u16::MAX, u16::MAX)
    );
    let long = GdkColor::parse("#123456789abc").unwrap();
    assert_eq!((long.red, long.green, long.blue), (0x1234, 0x5678, 0x9abc));
    assert!(GdkColor::parse("#12").is_err());
    assert!(GdkColor::parse("no-such-color").is_err());
    assert_eq!(long.to_string(), "#123456789abc");
    let copy = long;
    assert_eq!(copy, long, "copies compare equal");
    let other_pixel = GdkColor {
        pixel: OTHER_PIXEL,
        ..long
    };
    assert_eq!(other_pixel, long, "equality ignores the pixel");
    assert_ne!(red, long);
    assert_eq!(
        long.hash(),
        0x1234u32
            .wrapping_add(0x5678 << COLOR_HASH_GREEN_SHIFT)
            .wrapping_add(0x9abc << COLOR_HASH_BLUE_SHIFT)
            .wrapping_add(0x9abc >> COLOR_HASH_BLUE_WRAP),
        "gdk_color_hash"
    );

    let first = GdkRectangle {
        x: 0,
        y: 0,
        width: RECT_SIDE,
        height: RECT_SIDE,
    };
    let second = GdkRectangle {
        x: RECT_OFFSET,
        y: RECT_OFFSET,
        ..first
    };
    assert!(first.equal(&first) && !first.equal(&second));
    assert_eq!(
        first.intersect(&second).unwrap(),
        Some(GdkRectangle {
            x: RECT_OFFSET,
            y: RECT_OFFSET,
            width: RECT_SIDE - RECT_OFFSET,
            height: RECT_SIDE - RECT_OFFSET
        })
    );
    let far = GdkRectangle {
        x: RECT_SIDE * 2,
        ..first
    };
    assert_eq!(first.intersect(&far).unwrap(), None);
    let mut destination = second;
    assert!(!first.intersect_into(&far, &mut destination).unwrap());
    assert_eq!((destination.width, destination.height), (0, 0));
    assert_eq!(
        first.union(&second).unwrap(),
        GdkRectangle {
            x: 0,
            y: 0,
            width: RECT_SIDE + RECT_OFFSET,
            height: RECT_SIDE + RECT_OFFSET
        }
    );
}

#[test]
fn drawing_context_paints_one_frame() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let window = mapped_toplevel(&fixture);
        let native = window.widget().get_window().unwrap();
        let rect = PixelRect::new(PAINT_RECT.0, PAINT_RECT.1, PAINT_RECT.2, PAINT_RECT.3).unwrap();
        let context = run(&fixture, native.begin_paint_rect(rect)).unwrap();
        assert!(context.is_valid());
        assert!(same_window(&context.get_window(), &native));
        assert!(!context.get_clip().is_empty());
        assert!(context.get_cairo_context().is_ok());
        run(&fixture, native.end_paint(context.clone())).unwrap();
        assert!(!context.is_valid(), "the context ends with its frame");
        assert!(context.get_cairo_context().is_err());
        window.widget().destroy();
    });
}

#[test]
fn drag_context_source_state_and_cancel() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let window = mapped_toplevel(&fixture);
        let native = window.widget().get_window().unwrap();
        let mut atoms = GdkAtomTable::new();
        let target = atoms.intern("text/plain", false).unwrap();
        let drag = run(
            &fixture,
            GdkDragContext::begin_native(&native, fixture.display(), vec![target.clone()], None),
        )
        .unwrap();
        assert_eq!(drag.phase(), GdkDragPhase::Dragging);
        assert!(same_window(&drag.get_source_window(), &native));
        assert_eq!(drag.list_targets(), [target]);
        assert!(drag.get_dest_window().is_none());
        assert!(drag.get_selected_action().is_none());
        assert!(drag.get_suggested_action().is_none());
        let _ = (drag.get_actions(), drag.get_protocol());
        assert!(drag.get_drag_window().is_some(), "an owned icon window");
        let pointer = fixture
            .display()
            .get_default_seat()
            .unwrap()
            .get_pointer()
            .unwrap();
        assert!(
            drag.get_device() == pointer,
            "the default seat pointer drives"
        );
        drag.set_device(&pointer).unwrap();
        run(&fixture, drag.set_hotspot(HOTSPOT.0, HOTSPOT.1)).unwrap();

        let reasons = Rc::new(RefCell::new(Vec::new()));
        let sink = reasons.clone();
        drag.connect_cancel(move |reason| sink.borrow_mut().push(*reason));
        run(
            &fixture,
            drag.abort(GdkDragCancelReason::User, GDK_CURRENT_TIME),
        )
        .unwrap();
        assert_eq!(*reasons.borrow(), [GdkDragCancelReason::User]);
        assert_eq!(drag.phase(), GdkDragPhase::Cancelled);
        assert!(
            drag.set_device(&pointer).is_err(),
            "a cancelled drag is over"
        );
        assert!(
            run(
                &fixture,
                drag.abort(GdkDragCancelReason::User, GDK_CURRENT_TIME)
            )
            .is_err()
        );
        window.widget().destroy();
    });
}

#[test]
fn gl_context_options_and_realization() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let display = fixture.display().identity();
        let session = GdkGlSession::new(&display).unwrap();
        assert!(session.get_current().is_none());
        session.clear_current().unwrap();
        let context = session.create_context(None, None).unwrap();
        assert_eq!(context.get_display(), display);
        assert!(context.get_window().is_none() && context.get_shared_context().is_none());
        assert!(matches!(
            context.property(GdkGlContextProperty::Display),
            GdkGlContextValue::Display(got) if got == display
        ));
        assert!(matches!(
            context.property(GdkGlContextProperty::Window),
            GdkGlContextValue::Window(None)
        ));
        assert!(matches!(
            context.property(GdkGlContextProperty::SharedContext),
            GdkGlContextValue::SharedContext(None)
        ));
        assert!(!context.get_debug_enabled() && !context.get_forward_compatible());
        assert_eq!(context.get_required_version(), DESKTOP_GL_MINIMUM);
        assert!(!context.get_use_es(), "unrealized contexts report no ES");
        assert!(
            context.get_version().is_err(),
            "the version needs a realized context"
        );
        assert!(context.is_legacy().is_err());
        context.set_debug_enabled(true).unwrap();
        context.set_forward_compatible(true).unwrap();
        context.set_required_version(1, 0).unwrap();
        assert_eq!(
            context.get_required_version(),
            DESKTOP_GL_MINIMUM,
            "raised to GTK's desktop minimum"
        );
        assert!(context.get_debug_enabled() && context.get_forward_compatible());
        context.set_use_es(1).unwrap();
        context.set_required_version(0, 0).unwrap();
        assert_eq!(context.get_required_version(), ES_GL_MINIMUM);
        context.set_use_es(-1).unwrap();
        context.set_debug_enabled(false).unwrap();
        context.set_forward_compatible(false).unwrap();

        match context.realize(&session) {
            Ok(()) => {
                let info = context.make_current(&session).unwrap();
                assert!(
                    session
                        .get_current()
                        .is_some_and(|current| current.same_context(&context))
                );
                assert_eq!(context.get_version().unwrap(), (info.major, info.minor));
                let _ = context.is_legacy().unwrap();
                let shared = session.create_context(None, Some(&context)).unwrap();
                assert!(
                    shared
                        .get_shared_context()
                        .is_some_and(|parent| parent.same_context(&context))
                );
                session.clear_current().unwrap();
                assert!(session.get_current().is_none());
            }
            Err(error) => {
                assert!(refuses_cleanly(&error), "unexpected GL refusal {error:?}");
                assert!(context.get_version().is_err());
                assert!(session.get_current().is_none());
            }
        }
        let window = mapped_toplevel(&fixture);
        let native = window.widget().get_window().unwrap();
        let bound = session.create_context(Some(&native), None).unwrap();
        assert!(
            bound
                .get_window()
                .is_some_and(|got| same_window(&got, &native))
        );
        window.widget().destroy();
    });
}

#[test]
fn gl_area_defaults_round_trips_and_realize() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let session = GdkGlSession::new(&fixture.display().identity()).unwrap();
        let area = GlArea::new(session).unwrap();
        assert!(area.get_auto_render());
        assert!(!area.get_has_alpha() && !area.get_has_depth_buffer());
        assert!(!area.get_has_stencil_buffer() && !area.get_use_es());
        assert_eq!(area.get_required_version(), (0, 0));
        assert!(area.get_context().is_none() && area.get_error().is_none());
        assert!(matches!(
            area.property(GlAreaProperty::Context),
            GlAreaValue::Context(None)
        ));

        let log = crate::fixture::NameLog::watch_widget(&area.widget());
        for _ in 0..2 {
            area.set_auto_render(false);
            area.set_has_alpha(true);
            area.set_has_depth_buffer(true);
            area.set_has_stencil_buffer(true);
            area.set_use_es(true).unwrap();
        }
        for name in [
            "auto-render",
            "has-alpha",
            "has-depth-buffer",
            "has-stencil-buffer",
            "use-es",
        ] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        assert!(matches!(
            area.property(GlAreaProperty::HasAlpha),
            GlAreaValue::Boolean(true)
        ));
        area.set_property(GlAreaProperty::UseEs, GlAreaValue::Boolean(false))
            .unwrap();
        assert!(!area.get_use_es());
        assert!(
            area.set_property(GlAreaProperty::Context, GlAreaValue::Boolean(true))
                .is_err()
        );
        area.set_required_version(AREA_GL_VERSION.0, AREA_GL_VERSION.1)
            .unwrap();
        assert_eq!(area.get_required_version(), AREA_GL_VERSION);
        assert!(
            area.make_current().is_err(),
            "an unrealized area has no context"
        );
        assert!(area.attach_buffers().unwrap().is_none());
        area.queue_render().unwrap();

        let window = fixture.window();
        bind_text_services(&window.widget());
        window
            .set_child(Some(&OwnedWidget::new(area.clone())))
            .unwrap();
        area.widget().show().unwrap();
        let toplevel = window.widget();
        toplevel.show().unwrap();
        assert!(
            fixture.pump_until(|| area.widget().get_mapped()),
            "the area maps"
        );
        assert!(
            area.get_context().is_some() != area.get_error().is_some(),
            "realize either creates a context or records the GTK error"
        );
        if area.get_context().is_some() {
            area.make_current().unwrap();
            assert!(area.attach_buffers().unwrap().is_some());
        } else {
            assert_eq!(
                area.get_error().unwrap().message(),
                "OpenGL context creation failed"
            );
        }
        assert!(
            area.set_use_es(true).is_err(),
            "use-es is fixed once realized"
        );
        toplevel.destroy();
        assert!(area.get_context().is_none(), "unrealize drops the context");
    });
}
