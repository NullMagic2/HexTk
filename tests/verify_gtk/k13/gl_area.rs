//! Module: hex_toolkit.tests.verify_gtk.k13.gl_area
//! Purpose: Sweep GtkGLArea: property defaults, generic and typed writes with their notifies, the
//! required version and use-es before and after realize, unrealized make_current, attach_buffers
//! and queue_render, set_error and get_error, the realize/resize/render order with auto and manual
//! rendering, a self-disconnecting render handler, unrealize, destroy and failing create-context.
//! Created: 2026-11-24
//! Architecture: Rows come from probes/glarea.out (V/probes/gtk-k13/glarea.c, Mesa llvmpipe in a
//! sandbox without /dev/dri). The runner selects Mesa's software rasterizer
//! (LIBGL_ALWAYS_SOFTWARE=1, GALLIUM_DRIVER=llvmpipe); each realizing test also asserts that the
//! process holds no /dev/dri descriptor, so a hardware fallback would fail the test.

use crate::fixture::{NativeFixture, bind_text_services};
use crate::gtk_k13_support::{KEY_FIELDS, flag};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::gdk_gl::GdkGlSession;
use hex_toolkit::gl_area::{GlArea, GlAreaError, GlAreaProperty, GlAreaValue};
use hex_toolkit::{GdkGlError, OwnedWidget, Window};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const TABLE: &str = include_str!("probes/glarea.out");
/// The probe's spin after each draw request.
const SETTLE: Duration = Duration::from_millis(300);
const PROPERTIES: [(GlAreaProperty, bool); 5] = [
    (GlAreaProperty::AutoRender, false),
    (GlAreaProperty::HasAlpha, true),
    (GlAreaProperty::HasDepthBuffer, true),
    (GlAreaProperty::HasStencilBuffer, true),
    (GlAreaProperty::UseEs, true),
];

fn table() -> ProbeTable {
    ProbeTable::parse(TABLE, KEY_FIELDS)
}

type Log = Rc<RefCell<Vec<String>>>;

fn take(log: &Log) -> String {
    let rows = std::mem::take(&mut *log.borrow_mut());
    if rows.is_empty() {
        "-".to_owned()
    } else {
        rows.join(",")
    }
}

/// The probe's props() line.
fn props(area: &GlArea) -> String {
    let (major, minor) = area.get_required_version();
    format!(
        "auto={}|alpha={}|depth={}|stencil={}|es={}|version={major}.{minor}|context={}|error={}",
        flag(area.get_auto_render()),
        flag(area.get_has_alpha()),
        flag(area.get_has_depth_buffer()),
        flag(area.get_has_stencil_buffer()),
        flag(area.get_use_es()),
        if area.get_context().is_some() {
            "set"
        } else {
            "null"
        },
        if area.get_error().is_some() {
            "set"
        } else {
            "null"
        }
    )
}

fn value(area: &GlArea, property: GlAreaProperty) -> String {
    match area.property(property) {
        GlAreaValue::Boolean(value) => value.to_string(),
        GlAreaValue::Context(context) => if context.is_some() { "object" } else { "null" }.into(),
    }
}

/// Notify names of the area's own properties (the probe also sees widget notifies, which the
/// rows compared here never contain).
fn notes(area: &GlArea) -> Log {
    let log: Log = Rc::default();
    for property in PROPERTIES.iter().map(|(property, _)| *property) {
        let sink = log.clone();
        let name = property.name();
        area.widget().connect_notify(Some(name), move |_| {
            sink.borrow_mut().push(format!("notify:{name}"))
        });
    }
    log
}

/// No descriptor of this process points into /dev/dri: GL stayed on the software rasterizer.
fn assert_no_gpu_node() {
    let entries = std::fs::read_dir("/proc/self/fd").expect("fd table");
    for entry in entries.flatten() {
        if let Ok(target) = std::fs::read_link(entry.path()) {
            assert!(
                !target.starts_with("/dev/dri"),
                "a GPU node is open: {}",
                target.display()
            );
        }
    }
}

fn settle(fixture: &NativeFixture) {
    let start = Instant::now();
    fixture.pump_until(|| start.elapsed() >= SETTLE);
}

#[test]
fn gl_area_properties_errors_and_unrealized_calls_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("GLArea unrealized");
    let fixture = NativeFixture::open();
    let session = GdkGlSession::new(&fixture.display().identity()).unwrap();
    let area = GlArea::new(session).unwrap();
    let log = notes(&area);
    sweep.check(
        "properties",
        "defaults",
        props(&area),
        table.want("unrealized|defaults").into(),
    );
    for (property, wanted) in PROPERTIES {
        let name = property.name();
        area.set_property(property, GlAreaValue::Boolean(wanted))
            .unwrap();
        sweep.check(
            "set_property",
            name,
            format!("{}|{}", value(&area, property), take(&log)),
            table.want(&format!("unrealized|gset_{name}")).into(),
        );
        area.set_property(property, GlAreaValue::Boolean(wanted))
            .unwrap();
        sweep.check(
            "set_property same",
            name,
            format!("{}|{}", value(&area, property), take(&log)),
            table.want(&format!("unrealized|gset_same_{name}")).into(),
        );
    }
    area.set_auto_render(false);
    sweep.check(
        "typed same",
        "auto-render",
        take(&log),
        table.want("unrealized|typed_same_auto").into(),
    );
    area.set_has_alpha(true);
    sweep.check(
        "typed same",
        "has-alpha",
        take(&log),
        table.want("unrealized|typed_same_alpha").into(),
    );
    area.set_use_es(true).unwrap();
    sweep.check(
        "typed same",
        "use-es",
        take(&log),
        table.want("unrealized|typed_same_es").into(),
    );
    area.set_auto_render(true);
    area.set_has_alpha(false);
    area.set_has_depth_buffer(false);
    area.set_has_stencil_buffer(false);
    area.set_use_es(false).unwrap();
    sweep.check(
        "typed",
        "restore",
        take(&log),
        table.want("unrealized|typed_restore").into(),
    );
    area.set_required_version(3, 2).unwrap();
    sweep.check(
        "set_required_version",
        "unrealized",
        format!("{}|{}", props(&area), take(&log)),
        table.want("unrealized|required_version").into(),
    );
    area.set_required_version(0, 0).unwrap();
    // gtk_gl_area_make_current is guarded by g_return_if_fail(realized); HexTk refuses.
    assert!(matches!(area.make_current(), Err(GlAreaError::NotRealized)));
    sweep.check(
        "make_current",
        "unrealized",
        format!(
            "context={}",
            if area.get_context().is_some() {
                "set"
            } else {
                "null"
            }
        ),
        table.want("unrealized|make_current").into(),
    );
    sweep.check(
        "attach_buffers",
        "unrealized",
        area.attach_buffers().unwrap().is_none(),
        true,
    );
    area.queue_render().unwrap();
    sweep.check(
        "queue_render",
        "unrealized",
        format!("ok|{}", take(&log)),
        table.want("unrealized|queue_render").into(),
    );
    area.set_error(Some(Rc::new(GlAreaError::Gl(
        hex_toolkit::gdk_gl::GdkGlError::UnsupportedCapability("k13 profile"),
    ))));
    sweep.check("set_error", "get_error", area.get_error().is_some(), true);
    area.set_error(None);
    sweep.check(
        "set_error",
        "cleared",
        if area.get_error().is_some() {
            "set"
        } else {
            "null"
        },
        table.want("unrealized|clear_error"),
    );
    // The GDK GL error codes GTK reports: unsupported profile is code 2.
    assert_eq!(
        GdkGlError::from_code(2),
        Some(GdkGlError::UnsupportedProfile)
    );
    sweep.finish();
}

struct Mapped {
    fixture: NativeFixture,
    window: Window,
    area: GlArea,
    log: Log,
}

/// A mapped area in a native toplevel of the probe's default size, with logging handlers.
fn mapped(configure: impl FnOnce(&GlArea, &Log)) -> Mapped {
    let fixture = NativeFixture::open();
    let session = GdkGlSession::new(&fixture.display().identity()).unwrap();
    let area = GlArea::new(session).unwrap();
    let log: Log = Rc::default();
    configure(&area, &log);
    let window = fixture.window();
    bind_text_services(&window.widget());
    window.set_default_size(100, 80).unwrap();
    window
        .set_child(Some(&OwnedWidget::new(area.clone())))
        .unwrap();
    area.widget().show().unwrap();
    window.widget().show().unwrap();
    assert!(
        fixture.pump_until(|| area.widget().get_mapped()),
        "the area maps"
    );
    settle(&fixture);
    Mapped {
        fixture,
        window,
        area,
        log,
    }
}

fn logging(area: &GlArea, log: &Log) {
    let sink = log.clone();
    area.connect_resize(false, move |event| {
        sink.borrow_mut()
            .push(format!("resize({},{})", event.width, event.height))
    });
    let sink = log.clone();
    let weak = area.downgrade();
    area.connect_render(false, move |event| {
        let own = weak
            .upgrade()
            .and_then(|area| area.get_context())
            .is_some_and(|context| context.same_context(&event.context));
        sink.borrow_mut()
            .push(format!("render({})", if own { "own" } else { "other" }));
        true
    });
    let sink = log.clone();
    area.connect_render(true, move |_| {
        sink.borrow_mut().push("render-after".into());
        false
    });
}

/// Lets the toplevel's frames draw the area (the probe's spin after each request).
fn draw(state: &Mapped) {
    settle(&state.fixture);
}

#[test]
fn gl_area_realize_resize_and_render_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("GLArea realized");
    let state = mapped(|area, log| {
        logging(area, log);
        area.set_required_version(3, 2).unwrap();
    });
    let area = &state.area;
    assert_no_gpu_node();
    let Some(context) = area.get_context() else {
        panic!(
            "software GL context creation failed: {:?}",
            area.get_error().map(|e| e.message())
        );
    };
    let version = context.get_version().unwrap();
    if !take_has(&state.log, "render(own)") {
        draw(&state);
    }
    let want = table.want("mapped|realize");
    let want_signals: Vec<&str> = want
        .split('|')
        .next()
        .unwrap()
        .split(',')
        .filter(|item| !item.starts_with("notify:") && *item != "realize")
        .collect();
    let got = format!(
        "{}|context=set|version>=3.2={}|es={}",
        take(&state.log),
        flag(version >= (3, 2)),
        flag(context.get_use_es())
    );
    sweep.check(
        "realize",
        "signals and context",
        got,
        format!(
            "{}|{}",
            want_signals.join(","),
            want.split_once('|').unwrap().1
        ),
    );
    sweep.check(
        "properties",
        "mapped",
        props(area),
        table.want("mapped|props").into(),
    );
    assert!(area.set_required_version(4, 6).is_err());
    sweep.check(
        "set_required_version",
        "after realize",
        props(area),
        table.want("mapped|required_version_after_realize").into(),
    );
    assert!(area.set_use_es(true).is_err());
    sweep.check(
        "set_use_es",
        "after realize",
        format!("es={}|{}", flag(area.get_use_es()), take(&state.log)),
        table.want("mapped|use_es_after_realize").into(),
    );
    area.queue_render().unwrap();
    draw(&state);
    sweep.check(
        "queue_render",
        "auto",
        take(&state.log),
        table.want("mapped|queue_render").into(),
    );
    area.widget().queue_draw().unwrap();
    draw(&state);
    sweep.check(
        "queue_draw",
        "auto-render",
        take(&state.log),
        table.want("mapped|queue_draw_auto").into(),
    );
    area.set_auto_render(false);
    take(&state.log);
    area.widget().queue_draw().unwrap();
    draw(&state);
    sweep.check(
        "queue_draw",
        "manual",
        take(&state.log),
        table.want("mapped|queue_draw_manual").into(),
    );
    area.queue_render().unwrap();
    draw(&state);
    sweep.check(
        "queue_render",
        "manual",
        take(&state.log),
        table.want("mapped|queue_render_manual").into(),
    );
    // The probe resizes its toplevel; the NativeFixture runs no configure handling, so the new
    // allocation is given to the area directly, as the toplevel's size_allocate would.
    area.widget()
        .size_allocate(hex_toolkit::geometry::GdkRectangle {
            x: 0,
            y: 0,
            width: 120,
            height: 90,
        })
        .unwrap();
    area.widget().queue_draw().unwrap();
    draw(&state);
    sweep.check(
        "resize",
        "new allocation",
        take(&state.log),
        table.want("mapped|resized").into(),
    );
    area.make_current().unwrap();
    sweep.check(
        "make_current",
        "realized",
        flag(area.attach_buffers().unwrap().is_some()),
        "1".to_owned(),
    );
    // A render handler that disconnects itself still answers this emission; the next draw runs
    // only the after handler (on a fresh area, so the handler set is the probe's).
    let fresh = mapped_render_only(&state);
    sweep.check(
        "render handler",
        "self disconnect",
        fresh.0,
        table.want("signal|render_self_disconnect").into(),
    );
    sweep.check(
        "render handler",
        "after disconnect",
        fresh.1,
        table.want("signal|render_after_disconnect").into(),
    );
    state
        .fixture
        .context
        .wait_future(area.widget().unrealize(), Duration::from_secs(5))
        .expect("unrealize finishes")
        .unwrap();
    sweep.check(
        "unrealize",
        "drops the context",
        format!("{}|{}", props(area), take(&state.log)),
        table.want("unrealize|props").into(),
    );
    state.window.widget().destroy();
    sweep.check(
        "destroy",
        "properties",
        props(area),
        table.want("destroyed|props").into(),
    );
    assert_no_gpu_node();
    sweep.finish();
}

fn take_has(log: &Log, item: &str) -> bool {
    log.borrow().iter().any(|entry| entry == item)
}

/// Runs two draws with only the self-disconnecting render handler and the after handler
/// installed (a fresh area of the same window keeps the probe's handler set exact).
fn mapped_render_only(state: &Mapped) -> (String, String) {
    let log: Log = Rc::default();
    let session = GdkGlSession::new(&state.fixture.display().identity()).unwrap();
    let area = GlArea::new(session).unwrap();
    let sink = log.clone();
    area.connect_render(true, move |_| {
        sink.borrow_mut().push("render-after".into());
        false
    });
    let window = state.fixture.window();
    bind_text_services(&window.widget());
    window
        .set_child(Some(&OwnedWidget::new(area.clone())))
        .unwrap();
    area.widget().show().unwrap();
    window.widget().show().unwrap();
    assert!(state.fixture.pump_until(|| area.widget().get_mapped()));
    settle(&state.fixture);
    take(&log);
    let slot: Rc<RefCell<Option<hex_toolkit::signal::HandlerId>>> = Rc::default();
    let sink = log.clone();
    let inner = slot.clone();
    let weak = area.downgrade();
    let id = area.connect_render(false, move |_| {
        sink.borrow_mut().push("render(own)".into());
        if let (Some(area), Some(id)) = (weak.upgrade(), inner.borrow_mut().take()) {
            area.disconnect(id);
        }
        true
    });
    slot.replace(Some(id));
    area.queue_render().unwrap();
    settle(&state.fixture);
    let first = take(&log);
    area.queue_render().unwrap();
    settle(&state.fixture);
    let second = take(&log);
    window.widget().destroy();
    (first, second)
}

#[test]
fn gl_area_failing_create_context_matches_gtk() {
    let table = table();
    let mut sweep = Sweep::new("GLArea create-context failures");
    for (mode, case) in [(1, "handler_sets_error"), (2, "handler_returns_null")] {
        let state = mapped(|area, log| {
            let sink = log.clone();
            area.connect_create_context(false, move |area| {
                sink.borrow_mut().push("create-context".into());
                if mode == 1 {
                    area.set_error(Some(Rc::new(GlAreaError::Gl(
                        hex_toolkit::gdk_gl::GdkGlError::UnsupportedCapability("k13 refused"),
                    ))));
                }
                None
            });
            logging(area, log);
        });
        assert_no_gpu_node();
        if mode == 2 && !take_has(&state.log, "render(own)") {
            draw(&state);
        }
        let error = state
            .area
            .get_error()
            .map_or("null".to_owned(), |_| "set".to_owned());
        let got = format!(
            "{}|context={}|error={error}",
            take(&state.log),
            if state.area.get_context().is_some() {
                "set"
            } else {
                "null"
            }
        );
        let want = table.want(&format!("create_fail|{case}"));
        let want = match want.rsplit_once("|error=") {
            Some((head, error)) => format!(
                "{head}|error={}",
                if error == "null" { "null" } else { "set" }
            ),
            None => want.to_owned(),
        };
        sweep.check("create-context", case, got, want);
        state.window.widget().destroy();
    }
    sweep.finish();
}

#[test]
fn gl_area_destroyed_inside_render_emits_nothing_more() {
    // GTK 3.24.52 crashes when a render handler destroys its area (probe row "crash"); HexTk
    // completes the emission without the after handler and emits nothing afterwards.
    let table = table();
    assert_eq!(table.want("signal|destroy_in_render"), "crash");
    let state = mapped(|area, log| {
        let sink = log.clone();
        area.connect_render(true, move |_| {
            sink.borrow_mut().push("render-after".into());
            false
        });
    });
    take(&state.log);
    let sink = state.log.clone();
    let weak = state.area.downgrade();
    state.area.connect_render(false, move |_| {
        sink.borrow_mut().push("render(own)".into());
        if let Some(area) = weak.upgrade() {
            area.widget().destroy();
        }
        true
    });
    state.area.queue_render().unwrap();
    draw(&state);
    let first = take(&state.log);
    assert!(first.contains("render(own)"), "{first}");
    assert!(!first.contains("render-after"), "{first}");
    assert!(state.area.widget().is_destroyed());
    let _ = state.area.queue_render();
    draw(&state);
    assert_eq!(take(&state.log), "-");
    state.window.widget().destroy();
}
