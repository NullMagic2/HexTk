//! Module: hex_toolkit.tests.verify_gtk.r09.gllife
//! Purpose: Sweep GtkGLArea's virtual methods and life: a class overriding create_context
//! (chaining up), resize (chaining up) and render, against connected handlers, at realize and
//! render with every handled/unhandled combination; the setters and set_error while mapped (their
//! notifies and the renders they cause), a 1x1 resize, unrealize and re-realize, destroy and the
//! setters after it; create-context handlers that unrealize or destroy the area, against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/glife.out (V/probes/gtk2-r09/glife.c, Mesa llvmpipe in a sandbox without
//! /dev/dri). The runner selects Mesa's software rasterizer; every realizing test asserts that
//! no /dev/dri descriptor is open. Areas are 100x80 in a native toplevel of the runner's Xvfb.

use crate::fixture::{NativeFixture, bind_text_services};
use crate::gtk_r09_support::{Log, flag, push, take};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::gdk_gl::{GdkGlContext, GdkGlError, GdkGlSession};
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::gl_area::{
    GlArea, GlAreaClass, GlAreaError, GlAreaProperty, GlAreaRender, GlAreaResize,
};
use hex_toolkit::{OwnedWidget, Window};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const TABLE: &str = include_str!("probes/glife.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(300);
const NOTIFIED: [GlAreaProperty; 6] = [
    GlAreaProperty::AutoRender,
    GlAreaProperty::HasAlpha,
    GlAreaProperty::HasDepthBuffer,
    GlAreaProperty::HasStencilBuffer,
    GlAreaProperty::UseEs,
    GlAreaProperty::Context,
];

fn table() -> ProbeTable {
    ProbeTable::parse(TABLE, KEY_FIELDS)
}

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

/// GtkGLArea's own class behaviour, for chaining up.
struct Defaults;
impl GlAreaClass for Defaults {}

/// The probe's R9Area: logs each vfunc; render answers the chosen value.
struct Logging {
    log: Log,
    render: Cell<bool>,
}

impl GlAreaClass for Logging {
    fn create_context(&self, area: &GlArea) -> Result<Option<GdkGlContext>, GlAreaError> {
        push(&self.log, "vcreate");
        Defaults.create_context(area)
    }

    fn resize(&self, event: &GlAreaResize) -> Result<(), GlAreaError> {
        push(
            &self.log,
            format!("vresize({},{})", event.width, event.height),
        );
        Defaults.resize(event)
    }

    fn render(&self, event: &GlAreaRender) -> Result<bool, GlAreaError> {
        let own = event
            .area
            .get_context()
            .is_some_and(|context| context.same_context(&event.context));
        push(
            &self.log,
            format!("vrender({})", if own { "own" } else { "other" }),
        );
        Ok(self.render.get())
    }
}

struct Stage {
    fixture: NativeFixture,
    window: Window,
    area: GlArea,
    log: Log,
}

impl Stage {
    fn settle(&self) {
        let start = Instant::now();
        self.fixture.pump_until(|| start.elapsed() >= SETTLE);
    }
}

/// The probe's subclass_area + place: create-context (optionally re-entrant), resize, render
/// (answering the handled flag) and after handlers, in a mapped 100x80 toplevel.
fn stage(handled: bool, vrender: bool, create: Option<Rc<dyn Fn(&GlArea)>>) -> Stage {
    let fixture = NativeFixture::open();
    let session = GdkGlSession::new(&fixture.display().identity()).unwrap();
    let log: Log = Rc::default();
    let class = Rc::new(Logging {
        log: log.clone(),
        render: Cell::new(vrender),
    });
    let area = GlArea::with_class(session, class).unwrap();
    for property in NOTIFIED {
        let sink = log.clone();
        let name = property.name();
        area.widget()
            .connect_notify(Some(name), move |_| push(&sink, format!("notify:{name}")));
    }
    let sink = log.clone();
    area.connect_create_context(false, move |area| {
        push(&sink, "create-context");
        if let Some(react) = &create {
            react(area);
        }
        None
    });
    let sink = log.clone();
    area.connect_resize(false, move |e| {
        push(&sink, format!("resize({},{})", e.width, e.height))
    });
    let sink = log.clone();
    area.connect_resize(true, move |_| push(&sink, "resize-after"));
    let sink = log.clone();
    area.connect_render(false, move |_| {
        push(&sink, "render");
        handled
    });
    let sink = log.clone();
    area.connect_render(true, move |_| {
        push(&sink, "render-after");
        false
    });
    let window = fixture.window();
    bind_text_services(&window.widget());
    window.set_default_size(100, 80).unwrap();
    window
        .set_child(Some(&OwnedWidget::new(area.clone())))
        .unwrap();
    area.widget().show().unwrap();
    window.widget().show().unwrap();
    let mapped = fixture.pump_until(|| area.widget().get_mapped() || area.widget().is_destroyed());
    assert!(mapped, "the area maps");
    let stage = Stage {
        fixture,
        window,
        area,
        log,
    };
    stage.settle();
    stage
}

fn context(area: &GlArea) -> &'static str {
    if area.get_context().is_some() {
        "set"
    } else {
        "null"
    }
}

#[test]
fn gl_area_vfuncs_run_after_handlers_like_gtk() {
    let table = table();
    let mut sweep = Sweep::new("GLArea vfunc order");
    for handled in [false, true] {
        for vrender in [false, true] {
            let case = format!("h{}.v{}", flag(handled), flag(vrender));
            let s = stage(handled, vrender, None);
            assert_no_gpu_node();
            sweep.check(
                "realize",
                &case,
                format!("{}|context={}", take(&s.log), context(&s.area)),
                table.want(&format!("order|realize.{case}")).to_owned(),
            );
            s.area.queue_render().unwrap();
            s.settle();
            sweep.check(
                "queue_render",
                &case,
                take(&s.log),
                table.want(&format!("order|render.{case}")).to_owned(),
            );
            s.window.widget().destroy();
        }
    }
    sweep.finish();
}

fn gl_error(message: &'static str) -> Option<Rc<GlAreaError>> {
    Some(Rc::new(GlAreaError::Gl(GdkGlError::UnsupportedCapability(
        message,
    ))))
}

#[test]
fn gl_area_setters_errors_resize_and_life_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("GLArea life");
    let s = stage(true, true, None);
    let a = &s.area;
    take(&s.log);
    let step = |sweep: &mut Sweep, key: &str, got: String| {
        sweep.check(key, "", got, table.want(key).to_owned());
    };
    a.set_auto_render(false);
    s.settle();
    step(
        &mut sweep,
        "mapped|set_auto_render_false",
        format!("{}|{}", flag(a.get_auto_render()), take(&s.log)),
    );
    a.widget().queue_draw().unwrap();
    s.settle();
    step(&mut sweep, "mapped|draw_manual", take(&s.log));
    a.set_auto_render(true);
    s.settle();
    step(
        &mut sweep,
        "mapped|set_auto_render_true",
        format!("{}|{}", flag(a.get_auto_render()), take(&s.log)),
    );
    for (key, set, get) in [
        (
            "mapped|set_has_alpha",
            GlArea::set_has_alpha as fn(&GlArea, bool),
            GlArea::get_has_alpha as fn(&GlArea) -> bool,
        ),
        (
            "mapped|set_has_alpha_same",
            GlArea::set_has_alpha,
            GlArea::get_has_alpha,
        ),
        (
            "mapped|set_has_depth_buffer",
            GlArea::set_has_depth_buffer,
            GlArea::get_has_depth_buffer,
        ),
        (
            "mapped|set_has_stencil_buffer",
            GlArea::set_has_stencil_buffer,
            GlArea::get_has_stencil_buffer,
        ),
    ] {
        set(a, true);
        s.settle();
        step(
            &mut sweep,
            key,
            format!("{}|{}", flag(get(a)), take(&s.log)),
        );
    }
    a.set_has_stencil_buffer(false);
    a.set_has_depth_buffer(false);
    a.set_has_alpha(false);
    s.settle();
    take(&s.log);
    a.set_error(gl_error("r09 error"));
    a.widget().queue_draw().unwrap();
    s.settle();
    // GTK's row names the GError domain and code; HexTk's error is typed: compare "set".
    let error = if a.get_error().is_some() {
        "set"
    } else {
        "null"
    };
    let want = table.want("mapped|set_error");
    let want = match want.split_once('|') {
        Some((domain, rest)) if domain.starts_with("gdk-gl-error-quark") => format!("set|{rest}"),
        _ => want.to_owned(),
    };
    sweep.check(
        "mapped|set_error",
        "",
        format!("{error}|{}", take(&s.log)),
        want,
    );
    a.set_error(None);
    a.widget().queue_draw().unwrap();
    s.settle();
    step(
        &mut sweep,
        "mapped|clear_error",
        format!(
            "{}|{}",
            if a.get_error().is_some() {
                "set"
            } else {
                "null"
            },
            take(&s.log)
        ),
    );
    // The NativeFixture runs no configure handling: the 1x1 allocation the probe's toplevel
    // resize produces is given to the area as the toplevel's size_allocate would.
    a.widget()
        .size_allocate(GdkRectangle {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        })
        .unwrap();
    a.widget().queue_draw().unwrap();
    s.settle();
    step(&mut sweep, "mapped|resize_small", take(&s.log));
    s.fixture
        .context
        .wait_future(a.widget().unrealize(), Duration::from_secs(5))
        .expect("unrealize finishes")
        .unwrap();
    s.settle();
    step(
        &mut sweep,
        "unrealized|after_unrealize",
        format!("{}|context={}", take(&s.log), context(a)),
    );
    let _ = a.queue_render();
    let _ = a.widget().size_allocate(GdkRectangle {
        x: 0,
        y: 0,
        width: 140,
        height: 110,
    });
    s.settle();
    step(&mut sweep, "unrealized|resize_and_render", take(&s.log));
    a.widget().realize().unwrap();
    s.settle();
    assert_no_gpu_node();
    step(
        &mut sweep,
        "unrealized|realize_again",
        format!("{}|context={}", take(&s.log), context(a)),
    );
    a.widget().queue_draw().unwrap();
    s.settle();
    take(&s.log);
    s.window.widget().destroy();
    s.settle();
    step(
        &mut sweep,
        "destroyed|destroy",
        format!("{}|context={}", take(&s.log), context(a)),
    );
    // Terminal destroy: GTK's disposed area still takes the setters (probe auto=0, alpha,
    // depth, stencil 1) and an error; HexTk refuses them and keeps the last values.
    a.set_auto_render(false);
    a.set_has_alpha(true);
    a.set_has_depth_buffer(true);
    a.set_has_stencil_buffer(true);
    sweep.check(
        "destroyed setters",
        "refused",
        format!(
            "auto={}|alpha={}|depth={}|stencil={}|{}",
            flag(a.get_auto_render()),
            flag(a.get_has_alpha()),
            flag(a.get_has_depth_buffer()),
            flag(a.get_has_stencil_buffer()),
            take(&s.log)
        ),
        "auto=1|alpha=0|depth=0|stencil=0|-".to_owned(),
    );
    assert_eq!(
        table.want("destroyed|setters"),
        "auto=0|alpha=1|depth=1|stencil=1|-"
    );
    a.set_error(gl_error("late"));
    sweep.check(
        "destroyed set_error",
        "refused",
        a.get_error().is_none(),
        true,
    );
    assert_eq!(table.want("destroyed|set_error"), "set");
    let _ = a.queue_render();
    s.settle();
    step(&mut sweep, "destroyed|queue_render", take(&s.log));
    sweep.finish();
}

#[test]
fn gl_area_create_context_reentrant_handlers_are_safe() {
    // GTK 3.24.52 aborts when a create-context handler unrealizes or destroys its area (probe
    // rows "crash"); HexTk survives both: a destroyed area ends without context or render.
    let table = table();
    let mut sweep = Sweep::new("GLArea re-entrant create-context");
    for (case, destroy) in [
        ("unrealize_in_handler", false),
        ("destroy_in_handler", true),
    ] {
        assert_eq!(table.want(&format!("create|{case}")), "crash");
        let react: Rc<dyn Fn(&GlArea)> = Rc::new(move |area: &GlArea| {
            if destroy {
                area.widget().destroy();
            } else {
                let _ = area.widget().unrealize();
            }
        });
        let s = stage(true, true, Some(react));
        assert_no_gpu_node();
        let log = take(&s.log);
        sweep.check(
            case,
            "create-context ran once",
            log.matches("create-context").count(),
            1,
        );
        // An unrealize requested inside the handler runs after the realize (native operations
        // are never dropped halfway); either way the area stays consistent.
        sweep.check(
            case,
            "realized iff it has a context",
            s.area.widget().get_realized(),
            s.area.get_context().is_some(),
        );
        if destroy {
            sweep.check(case, "no render", log.contains("render"), false);
            sweep.check(case, "destroyed", s.area.widget().is_destroyed(), true);
            sweep.check(case, "no context", context(&s.area), "null");
        }
        s.window.widget().destroy();
    }
    sweep.finish();
}
