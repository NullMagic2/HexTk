//! Module: hex_toolkit.tests.verify_gtk.s04.cells
//! Purpose: Check the cell renderer constructors (fresh defaults, independence after extreme
//! writes on a sibling, every renderer state), object property lifecycle, get_aligned_area and
//! get_preferred_width overrides reached through the public calls, and the entry editor's
//! GtkCellEditable start_editing / editing_done / remove_widget against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/cells4.out (V/probes/gtk3-s04/cells4.c):
//! group|state|step|value. Renderer states are k06's (alone, viewed in a mapped tree view
//! column, orphaned by that view's destroy); editor states are alone, mapped and destroyed.
//! Keys reach the editor as its own event (gtk_widget_event) only while it is realized.

use crate::fixture::on_scenario_stack;
use crate::gtk_k06_support::{CellNotes, RENDERER_STATES, place_renderer};
use crate::gtk_s04_support::{Closer, KEY_FIELDS, Log, Rows};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::cell_renderer::{
    CellActivation, CellEditable, CellPaint, CellRenderContext, CellRenderer, CellRendererAccel,
    CellRendererClass, CellRendererCombo, CellRendererError, CellRendererFlags, CellRendererMode,
    CellRendererPixbuf, CellRendererProgress, CellRendererSpin, CellRendererSpinner,
    CellRendererText, CellRendererToggle, CellRequisition, CellResource, CellValue,
};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::column_store::{ColumnListStore, ColumnType};
use hex_toolkit::entry::Entry;
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::geometry::{PixelDimensions, PixelRect};
use hex_toolkit::image::{ImageGicon, ImagePixels};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::text_attributes::TextTagStyle;
use hex_toolkit::text_markup::TextMarkupRun;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/cells4.out");
const COMMON: [&str; 10] = [
    "mode",
    "xalign",
    "yalign",
    "xpad",
    "ypad",
    "width",
    "height",
    "visible",
    "sensitive",
    "is-expander",
];
const ICON_SIDE: u32 = 16;
const KEY_ESCAPE: u32 = 0xff1b;
const KEY_UP: u32 = 0xff52;
const KEY_DOWN: u32 = 0xff54;
const KEY_A: u32 = 0x61;
const KEY_RETURN: u32 = 0xff0d;
const ALL_FLAGS: u32 = 0x7f;
const HUGE: u32 = 100_000;
/// GTK aborts on its own assertion (gtkcellrenderer.c:1796) when an aligned area leaves the
/// cell area; HexTk refuses it with InvalidMetrics.
const OUTSIDE_ABORT: &str = "crash";

struct Class {
    name: &'static str,
    make: fn() -> CellRenderer,
    extra: &'static [&'static str],
}

const CLASSES: [Class; 8] = [
    Class {
        name: "text",
        make: || CellRendererText::new().renderer(),
        extra: &[
            "text",
            "editable",
            "wrap-width",
            "width-chars",
            "scale",
            "single-paragraph-mode",
        ],
    },
    Class {
        name: "toggle",
        make: || CellRendererToggle::new().renderer(),
        extra: &[
            "active",
            "activatable",
            "radio",
            "inconsistent",
            "indicator-size",
        ],
    },
    Class {
        name: "pixbuf",
        make: || CellRendererPixbuf::new().renderer(),
        extra: &[
            "icon-name",
            "stock-size",
            "follow-state",
            "pixbuf",
            "gicon",
            "surface",
        ],
    },
    Class {
        name: "progress",
        make: || CellRendererProgress::new().renderer(),
        extra: &["value", "pulse", "text", "text-xalign", "inverted"],
    },
    Class {
        name: "spinner",
        make: || CellRendererSpinner::new().renderer(),
        extra: &["active", "pulse", "size"],
    },
    Class {
        name: "accel",
        make: || CellRendererAccel::new().renderer(),
        extra: &[
            "accel-key",
            "accel-mods",
            "keycode",
            "accel-mode",
            "text",
            "editable",
        ],
    },
    Class {
        name: "combo",
        make: || CellRendererCombo::new().renderer(),
        extra: &["has-entry", "text-column", "model", "text", "editable"],
    },
    Class {
        name: "spin",
        make: || CellRendererSpin::new().renderer(),
        extra: &["climb-rate", "digits", "adjustment", "text"],
    },
];

/// A value as cells4.c's pv prints it: enums and integers decimal, floats with three decimals,
/// objects "object", boxed values (surfaces, attribute lists) "boxed".
fn shown(value: &CellValue) -> String {
    match value {
        CellValue::Bool(value) => value.to_string(),
        CellValue::I32(value) => value.to_string(),
        CellValue::U32(value) => value.to_string(),
        CellValue::F32(value) => format!("{value:.3}"),
        CellValue::F64(value) => format!("{value:.3}"),
        CellValue::String(value) => value.clone().unwrap_or_else(|| "null".to_owned()),
        CellValue::Mode(mode) => (*mode as i32).to_string(),
        CellValue::Resource(CellResource::Surface(value)) => {
            if value.is_some() { "boxed" } else { "null" }.to_owned()
        }
        CellValue::Resource(resource) => {
            let present = match resource {
                CellResource::Model(value) => value.is_some(),
                CellResource::Adjustment(value) => value.is_some(),
                CellResource::Pixels(value) => value.is_some(),
                CellResource::Gicon(value) => value.is_some(),
                CellResource::Surface(value) => value.is_some(),
            };
            if present { "object" } else { "null" }.to_owned()
        }
        CellValue::TextRuns(value) => if value.is_some() { "boxed" } else { "null" }.to_owned(),
        other => format!("{other:?}"),
    }
}

fn value(renderer: &CellRenderer, name: &str) -> String {
    renderer
        .get_property(name)
        .map_or_else(|error| format!("error {error:?}"), |value| shown(&value))
}

fn props(renderer: &CellRenderer, extra: &[&str]) -> String {
    COMMON
        .iter()
        .chain(extra)
        .map(|name| format!("{name}={}", value(renderer, name)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn set(renderer: &CellRenderer, name: &str, value: CellValue) {
    if let Err(error) = renderer.set_property(name, value) {
        panic!("{name}: {error:?}");
    }
}

/// cells4.c extreme(): the same writes in the same order.
fn extreme(renderer: &CellRenderer, class: &str) {
    set(
        renderer,
        "mode",
        CellValue::Mode(CellRendererMode::Editable),
    );
    set(renderer, "xalign", CellValue::F32(1.0));
    set(renderer, "yalign", CellValue::F32(0.0));
    set(renderer, "xpad", CellValue::U32(1000));
    set(renderer, "ypad", CellValue::U32(1000));
    set(renderer, "width", CellValue::I32(HUGE as i32));
    set(renderer, "height", CellValue::I32(HUGE as i32));
    set(renderer, "visible", CellValue::Bool(false));
    set(renderer, "sensitive", CellValue::Bool(false));
    set(renderer, "is-expander", CellValue::Bool(true));
    let writes: Vec<(&str, CellValue)> = match class {
        "text" => vec![
            ("text", CellValue::String(Some("x".to_owned()))),
            ("wrap-width", CellValue::I32(HUGE as i32)),
            ("scale", CellValue::F64(10.0)),
        ],
        "toggle" => vec![
            ("active", CellValue::Bool(true)),
            ("radio", CellValue::Bool(true)),
            ("indicator-size", CellValue::I32(1000)),
        ],
        "pixbuf" => vec![
            ("icon-name", CellValue::String(Some("edit-copy".to_owned()))),
            ("stock-size", CellValue::U32(6)),
        ],
        "progress" => vec![
            ("value", CellValue::I32(100)),
            ("pulse", CellValue::I32(HUGE as i32)),
            ("inverted", CellValue::Bool(true)),
        ],
        "spinner" => vec![
            ("active", CellValue::Bool(true)),
            ("pulse", CellValue::U32(HUGE)),
        ],
        "accel" => vec![
            ("accel-key", CellValue::U32(KEY_A)),
            ("accel-mods", CellValue::U32(1 << 2)),
            ("accel-mode", CellValue::I32(1)),
        ],
        "combo" => vec![
            ("has-entry", CellValue::Bool(false)),
            ("text-column", CellValue::I32(HUGE as i32)),
        ],
        "spin" => vec![
            ("digits", CellValue::U32(20)),
            ("climb-rate", CellValue::F64(1000.0)),
        ],
        other => panic!("no class {other}"),
    };
    for (name, value) in writes {
        set(renderer, name, value);
    }
}

#[test]
fn renderer_constructors_start_at_gtk_defaults_independently_in_every_state() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("renderer constructors");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        for class in &CLASSES {
            let a = (class.make)();
            rows.check("ctor", class.name, "fresh", props(&a, class.extra));
            extreme(&a, class.name);
            rows.check("ctor", class.name, "extreme", props(&a, class.extra));
            let b = (class.make)();
            rows.check("ctor", class.name, "independent", props(&b, class.extra));
            for state in RENDERER_STATES {
                let renderer = (class.make)();
                let placed = place_renderer(&scene, &renderer, state);
                let notes = CellNotes::watch(&renderer);
                let step = format!("{} placed", class.name);
                rows.check("ctor", state, &step, props(&renderer, class.extra));
                set(&renderer, "xalign", CellValue::F32(0.25));
                let got = format!("{} {}", value(&renderer, "xalign"), notes.take());
                rows.check("ctor", state, &format!("{} xalign", class.name), got);
                drop(placed);
                let step = format!("{} after view", class.name);
                rows.check("ctor", state, &step, props(&renderer, class.extra));
            }
        }
        sweep.finish();
    });
}

fn pixels() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap();
    let clear = RgbaPixel {
        red: 0,
        green: 0,
        blue: 0,
        alpha: 0,
    };
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, clear).unwrap(),
        RgbProfile::Srgb,
    ))
}

/// Writes the object, the same object again, then (after the view is gone) nothing, printing
/// the value read back and the notify names of each write.
fn object_rows(
    rows: &mut Rows,
    scene: &Scene,
    state: &str,
    make: fn() -> CellRenderer,
    name: &str,
    object: CellValue,
    none: CellValue,
) {
    let renderer = make();
    let placed = place_renderer(scene, &renderer, state);
    let notes = CellNotes::watch(&renderer);
    for step in ["set", "same"] {
        let _ = renderer.set_property(name, object.clone());
        let got = format!("{} {}", value(&renderer, name), notes.take());
        rows.check("obj", state, &format!("{name} {step}"), got);
    }
    drop(placed);
    let _ = renderer.set_property(name, none);
    let got = format!("{} {}", value(&renderer, name), notes.take());
    rows.check("obj", state, &format!("{name} null"), got);
}

#[test]
fn renderer_object_properties_take_objects_and_none_in_every_state_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("renderer object properties");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let pixbuf = || CellRendererPixbuf::new().renderer();
        for state in RENDERER_STATES {
            for name in ["pixbuf", "pixbuf-expander-open", "pixbuf-expander-closed"] {
                let object = CellValue::Resource(CellResource::Pixels(Some(pixels())));
                let none = CellValue::Resource(CellResource::Pixels(None));
                object_rows(&mut rows, &scene, state, pixbuf, name, object, none);
            }
            let names: Arc<[Arc<str>]> = Arc::from(vec![Arc::from("edit-copy")]);
            let gicon = CellValue::Resource(CellResource::Gicon(Some(Arc::new(
                ImageGicon::Themed(names),
            ))));
            let none = CellValue::Resource(CellResource::Gicon(None));
            object_rows(&mut rows, &scene, state, pixbuf, "gicon", gicon, none);
            let surface = Arc::new(pixels().surface().clone());
            let surface = CellValue::Resource(CellResource::Surface(Some(surface)));
            let none = CellValue::Resource(CellResource::Surface(None));
            object_rows(&mut rows, &scene, state, pixbuf, "surface", surface, none);
            let adjustment = Adjustment::new(1.0, 0.0, 10.0, 1.0, 1.0, 0.0).unwrap();
            let object = CellValue::Resource(CellResource::Adjustment(Some(adjustment)));
            let none = CellValue::Resource(CellResource::Adjustment(None));
            let spin = || CellRendererSpin::new().renderer();
            object_rows(&mut rows, &scene, state, spin, "adjustment", object, none);
            let run = TextMarkupRun {
                bytes: 0..1,
                style: Rc::new(TextTagStyle::default()),
            };
            let object = CellValue::TextRuns(Some(Rc::new(vec![run])));
            let text = || CellRendererText::new().renderer();
            let none = CellValue::TextRuns(None);
            object_rows(&mut rows, &scene, state, text, "attributes", object, none);
            let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
            let object = CellValue::Resource(CellResource::Model(Some(store.model().clone())));
            let none = CellValue::Resource(CellResource::Model(None));
            let combo = || CellRendererCombo::new().renderer();
            object_rows(&mut rows, &scene, state, combo, "model", object, none);
        }
        sweep.finish();
    });
}

/// cells4.c AlignR: get_aligned_area logs and insets by one when it can (or leaves the cell
/// when outside is set); get_preferred_width 20/40 and get_preferred_height 10/14 log.
struct Aligned {
    log: Log,
    outside: Cell<bool>,
}

fn rect(r: PixelRect) -> String {
    format!("{},{},{},{}", r.x(), r.y(), r.width(), r.height())
}

impl CellRendererClass for Aligned {
    fn get_aligned_area(
        &self,
        _r: &CellRenderer,
        _c: &CellRenderContext,
        flags: CellRendererFlags,
        area: PixelRect,
    ) -> Result<PixelRect, CellRendererError> {
        self.log
            .push(format!("aligned:{:#x}:{}", flags.bits(), rect(area)));
        if self.outside.get() {
            return PixelRect::new(area.x() - 1, area.y(), area.width() + 5, area.height())
                .map_err(|_| CellRendererError::InvalidMetrics);
        }
        if area.width() >= 2 && area.height() >= 2 {
            return PixelRect::new(
                area.x() + 1,
                area.y() + 1,
                area.width() - 2,
                area.height() - 2,
            )
            .map_err(|_| CellRendererError::InvalidMetrics);
        }
        Ok(area)
    }

    fn get_preferred_width(
        &self,
        _r: &CellRenderer,
        _c: &CellRenderContext,
    ) -> Result<CellRequisition, CellRendererError> {
        self.log.push("pw");
        Ok(CellRequisition {
            minimum: 20,
            natural: 40,
        })
    }

    fn get_preferred_height(
        &self,
        _r: &CellRenderer,
        _c: &CellRenderContext,
    ) -> Result<CellRequisition, CellRendererError> {
        self.log.push("ph");
        Ok(CellRequisition {
            minimum: 10,
            natural: 14,
        })
    }

    fn render(
        &self,
        _r: &CellRenderer,
        _c: &CellRenderContext,
        _a: &CellActivation,
    ) -> Result<CellPaint, CellRendererError> {
        Ok(CellPaint::default())
    }
}

fn pair(log: &Log, request: Result<CellRequisition, CellRendererError>) -> String {
    let request = request.map_or("error".to_owned(), |r| {
        format!("{} {}", r.minimum, r.natural)
    });
    format!("{request} {}", log.take())
}

fn aligned(
    log: &Log,
    renderer: &CellRenderer,
    host: &CellRenderContext,
    flags: u32,
    area: PixelRect,
) -> String {
    let flags = CellRendererFlags::from_bits(flags).unwrap();
    let out = renderer
        .get_aligned_area(host, flags, area)
        .map_or("refused".to_owned(), rect);
    format!("{out} {}", log.take())
}

#[test]
fn aligned_area_and_preferred_width_overrides_take_edge_areas_and_fixed_sizes_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let view = TreeView::new().unwrap();
        let widget = view.widget();
        let _host = scene.place(&OwnedWidget::new(view), Phase::Mapped);
        let host = CellRenderContext::for_widget(&widget).unwrap();
        let mut sweep = Sweep::new("aligned area and preferred width overrides");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let r = |x, y, w, h| PixelRect::new(x, y, w, h).unwrap();
        let areas = [
            ("100x30", r(0, 0, 100, 30), 0),
            ("1x1 at 5,7 selected+prelit", r(5, 7, 1, 1), 0x3),
            ("0x0", r(0, 0, 0, 0), 0),
            (
                "huge at -50,-60 all flags",
                r(-50, -60, HUGE, HUGE),
                ALL_FLAGS,
            ),
        ];
        for state in RENDERER_STATES {
            let log = Log::default();
            let class = Rc::new(Aligned {
                log: log.clone(),
                outside: Cell::new(false),
            });
            let renderer = CellRenderer::new(class.clone());
            let placed = place_renderer(&scene, &renderer, state);
            // Open (tree_view_column.rs requested_width measures the cells, GTK reads the area
            // context): an empty mapped view asks HexTk's renderer for sizes, never GTK's.
            log.clear();
            for (name, area, flags) in areas {
                let got = aligned(&log, &renderer, &host, flags, area);
                rows.check("vfunc", state, &format!("aligned {name}"), got);
            }
            let got = pair(&log, renderer.get_preferred_width(&host));
            rows.check("vfunc", state, "preferred_width", got);
            for fixed in [0, 1, HUGE as i32] {
                renderer.set_fixed_size(fixed, -1).unwrap();
                let got = pair(&log, renderer.get_preferred_width(&host));
                let step = format!("preferred_width fixed {fixed}");
                rows.check("vfunc", state, &step, got);
            }
            renderer.set_fixed_size(-1, -1).unwrap();
            renderer.set_padding(3, 4).unwrap();
            let got = pair(&log, renderer.get_preferred_width(&host));
            rows.check("vfunc", state, "preferred_width padded", got);
            renderer.set_padding(0, 0).unwrap();
            for height in [0, HUGE] {
                let got = pair(&log, renderer.get_preferred_width_for_height(&host, height));
                rows.check("vfunc", state, &format!("width_for_height {height}"), got);
            }
            let size = renderer
                .get_preferred_size(&host)
                .map_or("error".to_owned(), |s| {
                    format!(
                        "{}x{} {}x{}",
                        s.minimum.width, s.minimum.height, s.natural.width, s.natural.height
                    )
                });
            let got = format!("{size} {}", log.take());
            rows.check("vfunc", state, "preferred_size", got);
            drop(placed);
            let got = pair(&log, renderer.get_preferred_width(&host));
            rows.check("vfunc", state, "preferred_width after view", got);
            let got = aligned(&log, &renderer, &host, 0, r(0, 0, 100, 30));
            rows.check("vfunc", state, "aligned after view", got);
            if state == "alone" {
                class.outside.set(true);
                let got = renderer
                    .get_aligned_area(&host, CellRendererFlags::default(), r(0, 0, 100, 30))
                    .map_or("refused", |_| "accepted");
                let step = "aligned outside the cell";
                let got = if got == "refused" { OUTSIDE_ABORT } else { got };
                rows.check("vfunc", state, step, got);
            }
        }
        sweep.finish();
    });
}

fn key_event(keyval: u32) -> GdkEvent {
    let mut event = GdkEvent::new(GdkEventType::KeyPress);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state: 0,
            keyval,
            hardware_keycode: 0,
            group: 0,
            is_modifier: false,
            text: Vec::new(),
        })
        .unwrap();
    event
}

/// The editor's own key event (gtk_widget_event), skipped like the probe's when it has no
/// window (alone or destroyed).
fn key(scene: &Scene, editor: &CellEditable, keyval: u32) {
    let entry = editor.entry().widget();
    if !entry.get_realized() || entry.is_destroyed() {
        return;
    }
    let runtime = scene.runtime().event_runtime().expect("an event runtime");
    let _ = runtime.widget_event(&entry, &key_event(keyval));
}

struct Editor {
    editor: CellEditable,
    _placed: Option<crate::sweep::Placed>,
}

fn editor(scene: &Scene, state: &str, log: &Log) -> Editor {
    let editor = CellEditable::new(Entry::new("").unwrap(), "0");
    let sink = log.clone();
    editor.connect_editing_done(move |_| sink.push("done"));
    let sink = log.clone();
    editor.connect_remove_widget(move |_| sink.push("remove"));
    let placed = (state != "alone").then(|| {
        let placed = scene.place(&editor.object(), Phase::Mapped);
        let _ = editor.entry().widget().grab_focus();
        placed
    });
    if state == "destroyed" {
        editor.widget().destroy();
    }
    log.clear();
    Editor {
        editor,
        _placed: placed,
    }
}

fn canceled(log: &Log, editor: &CellEditable) -> String {
    format!(
        "{} canceled:{}",
        log.take(),
        u8::from(editor.editing_canceled())
    )
}

#[test]
fn entry_cell_editable_listens_only_after_start_editing_and_not_after_destroy_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("entry cell editable");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        for state in ["alone", "mapped", "destroyed"] {
            let log = Log::default();
            let held = editor(&scene, state, &log);
            let e = &held.editor;
            key(&scene, e, KEY_ESCAPE);
            rows.check("editable", state, "escape before start", canceled(&log, e));
            let _ = e.entry().activate();
            rows.check("editable", state, "activate before start", log.take());
            let _ = e.start_editing();
            rows.check("editable", state, "start null event", log.take());
            key(&scene, e, KEY_A);
            rows.check(
                "editable",
                state,
                "plain key after start",
                canceled(&log, e),
            );
            key(&scene, e, KEY_ESCAPE);
            rows.check("editable", state, "escape after start", canceled(&log, e));
            drop(held);

            let held = editor(&scene, state, &log);
            let e = &held.editor;
            let _ = e.start_editing_with_event(Some(&key_event(KEY_RETURN)));
            rows.check("editable", state, "start key event", log.take());
            let _ = e.entry().activate();
            rows.check("editable", state, "activate after start", canceled(&log, e));
            key(&scene, e, KEY_UP);
            rows.check("editable", state, "up after start", canceled(&log, e));
            drop(held);

            let held = editor(&scene, state, &log);
            let e = &held.editor;
            let _ = e.start_editing();
            let _ = e.start_editing();
            let _ = e.entry().activate();
            rows.check("editable", state, "activate after two starts", log.take());
            key(&scene, e, KEY_ESCAPE);
            let got = canceled(&log, e);
            rows.check("editable", state, "escape after two starts", got);
            drop(held);

            let held = editor(&scene, state, &log);
            let e = &held.editor;
            e.editing_done();
            rows.check("editable", state, "editing_done unstarted", log.take());
            e.editing_done();
            rows.check("editable", state, "editing_done again", log.take());
            e.remove_widget();
            e.remove_widget();
            rows.check("editable", state, "remove_widget twice", log.take());
            let _ = e.start_editing();
            key(&scene, e, KEY_DOWN);
            let got = canceled(&log, e);
            rows.check("editable", state, "down after removed and restarted", got);
            drop(held);
        }
        sweep.finish();
    });
}
