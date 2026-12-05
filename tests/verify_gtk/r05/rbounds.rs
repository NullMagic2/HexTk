//! Module: hex_toolkit.tests.verify_gtk.r05.rbounds
//! Purpose: Check GtkCellRenderer's size, alignment, state, render and request calls with zero,
//! tiny and huge inputs (legacy and width-for-height classes, alone and orphaned) with the
//! virtual methods each runs; text renderer editing; toggled and toggle accessors; GTK 3.24.
//! Created: 2026-11-28
//! Architecture: Rows come from probes/rbounds.out (V/probes/gtk2-r05/rbounds.c):
//! class|state|step|value|[vfuncs]. The classes are the k06 vfuncs twins on a mapped tree view
//! host. The built-in text renderer reports editing through its signals and CellTextClass.

use crate::fixture::on_scenario_stack;
use crate::gtk_k06_support::{CellNotes, place_renderer};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::{
    CellActivation, CellDimensions, CellEditable, CellEdited, CellEditingStarted, CellPaint,
    CellRenderContext, CellRenderer, CellRendererClass, CellRendererError, CellRendererFlags,
    CellRendererMode, CellRendererText, CellRendererToggle, CellRequestMode, CellRequisition,
    CellTextClass, CellToggleClass, CellToggled, CellValue,
};
use hex_toolkit::entry::Entry;
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/rbounds.out");
const KEY_FIELDS: usize = 3;
const STATES: [&str; 2] = ["alone", "orphaned"];
/// GTK aborts on its own assertion (gtkcellrenderer.c:1799) for an aligned area smaller than a
/// width-for-height cell's request; HexTk clamps the aligned area into the cell area instead.
const ALIGNED_ABORT: &str = "crash";

type Log = Rc<RefCell<Vec<String>>>;

fn note(log: &Log, entry: String) {
    log.borrow_mut().push(entry);
}

fn rect(r: PixelRect) -> String {
    format!("{},{},{},{}", r.x(), r.y(), r.width(), r.height())
}

fn log_render(log: &Log, a: &CellActivation) {
    note(
        log,
        format!(
            "render:{}:{}:{:#x}",
            rect(a.background_area),
            rect(a.cell_area),
            a.flags.bits()
        ),
    );
}

struct Legacy(Log);

impl CellRendererClass for Legacy {
    fn get_size(
        &self,
        _r: &CellRenderer,
        _c: &CellRenderContext,
    ) -> Result<CellDimensions, CellRendererError> {
        note(&self.0, "get_size:null".to_owned());
        Ok(CellDimensions {
            width: 30,
            height: 12,
        })
    }

    fn render(
        &self,
        _r: &CellRenderer,
        _c: &CellRenderContext,
        a: &CellActivation,
    ) -> Result<CellPaint, CellRendererError> {
        log_render(&self.0, a);
        Ok(CellPaint::default())
    }
}

struct Modern(Log);

impl CellRendererClass for Modern {
    fn get_request_mode(&self, _r: &CellRenderer) -> CellRequestMode {
        note(&self.0, "get_request_mode".to_owned());
        CellRequestMode::WidthForHeight
    }

    fn get_preferred_width(
        &self,
        _r: &CellRenderer,
        _c: &CellRenderContext,
    ) -> Result<CellRequisition, CellRendererError> {
        note(&self.0, "get_preferred_width".to_owned());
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
        note(&self.0, "get_preferred_height".to_owned());
        Ok(CellRequisition {
            minimum: 10,
            natural: 14,
        })
    }

    fn get_preferred_width_for_height(
        &self,
        _r: &CellRenderer,
        _c: &CellRenderContext,
        height: u32,
    ) -> Result<CellRequisition, CellRendererError> {
        note(&self.0, format!("get_preferred_width_for_height:{height}"));
        Ok(CellRequisition {
            minimum: height + 5,
            natural: height + 9,
        })
    }

    fn get_preferred_height_for_width(
        &self,
        _r: &CellRenderer,
        _c: &CellRenderContext,
        width: u32,
    ) -> Result<CellRequisition, CellRendererError> {
        note(&self.0, format!("get_preferred_height_for_width:{width}"));
        Ok(CellRequisition {
            minimum: 11,
            natural: 15,
        })
    }

    fn render(
        &self,
        _r: &CellRenderer,
        _c: &CellRenderContext,
        a: &CellActivation,
    ) -> Result<CellPaint, CellRendererError> {
        log_render(&self.0, a);
        Ok(CellPaint::default())
    }
}

/// A custom editable class: start_editing makes an entry editor; the editing methods log.
struct Editing(Log);

impl CellRendererClass for Editing {
    fn start_editing(
        &self,
        _r: &CellRenderer,
        _c: &CellRenderContext,
        a: &CellActivation,
    ) -> Result<Option<CellEditable>, CellRendererError> {
        Ok(Some(CellEditable::new(
            Entry::new("").map_err(|_| CellRendererError::InvalidValue)?,
            &a.path,
        )))
    }

    fn editing_started(&self, _r: &CellRenderer, event: &CellEditingStarted) {
        note(&self.0, format!("editing_started:{}:entry", event.path));
    }

    fn editing_canceled(&self, _r: &CellRenderer) {
        note(&self.0, "editing_canceled".to_owned());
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

struct TextLog(Log);

impl CellTextClass for TextLog {
    fn edited(&self, _r: &CellRenderer, event: &CellEdited) {
        note(&self.0, format!("edited:{}:{}", event.path, event.new_text));
    }
}

struct ToggleLog(Log);

impl CellToggleClass for ToggleLog {
    fn toggled(&self, _r: &CellRenderer, event: &CellToggled) {
        note(&self.0, format!("toggled:{}", event.path));
    }
}

struct Rows<'a> {
    class: &'a str,
    state: &'a str,
    log: Log,
    out: Vec<(String, String)>,
}

impl Rows<'_> {
    fn row(&mut self, step: &str, value: String) {
        let calls = std::mem::take(&mut *self.log.borrow_mut()).join(",");
        self.out.push((
            format!("{}|{}|{step}", self.class, self.state),
            format!("{value}|[{calls}]"),
        ));
    }
}

fn pair(value: Result<CellRequisition, CellRendererError>) -> String {
    value.map_or("error".to_owned(), |r| {
        format!("{},{}", r.minimum, r.natural)
    })
}

fn area(x: i64, y: i64, w: u32, h: u32) -> PixelRect {
    PixelRect::new(x, y, w, h).unwrap()
}

const AREAS: [(&str, (i64, i64, u32, u32)); 3] = [
    ("0x0", (0, 0, 0, 0)),
    ("10x5", (5, 6, 10, 5)),
    ("100x30", (0, 0, 100, 30)),
];

fn size_rows(rows: &mut Rows, renderer: &CellRenderer, host: &CellRenderContext) {
    rows.log.borrow_mut().clear();
    for size in [0u32, 1, 100_000] {
        rows.row(
            &format!("hfw {size}"),
            pair(renderer.get_preferred_height_for_width(host, size)),
        );
        rows.row(
            &format!("wfh {size}"),
            pair(renderer.get_preferred_width_for_height(host, size)),
        );
    }
    let value = renderer
        .get_size(host, None)
        .map_or("error".to_owned(), |s| {
            format!("-7,-7,{},{}", s.width, s.height)
        });
    rows.row("get_size null", value);
    for padded in [false, true] {
        if padded {
            renderer.set_alignment(1.0, 1.0).unwrap();
            renderer.set_padding(3, 2).unwrap();
        }
        let prefix = if padded { "end padded " } else { "" };
        for (name, (x, y, w, h)) in AREAS {
            let value = renderer
                .get_size(host, Some(area(x, y, w, h)))
                .map_or("error".to_owned(), |s| {
                    format!("{},{},{},{}", s.x_offset, s.y_offset, s.width, s.height)
                });
            rows.row(&format!("get_size {prefix}{name}"), value);
            let value = renderer
                .get_aligned_area(host, CellRendererFlags::default(), area(x, y, w, h))
                .map_or("error".to_owned(), rect);
            rows.row(&format!("get_aligned_area {prefix}{name}"), value);
        }
    }
    renderer.set_alignment(0.5, 0.5).unwrap();
    renderer.set_padding(0, 0).unwrap();
    renderer.set_fixed_size(25, 7).unwrap();
    let mode = match renderer.get_request_mode() {
        CellRequestMode::HeightForWidth => 0,
        CellRequestMode::WidthForHeight => 1,
        CellRequestMode::ConstantSize => 2,
    };
    rows.row("get_request_mode fixed", mode.to_string());
    let value = renderer
        .get_preferred_size(host)
        .map_or("error".to_owned(), |s| {
            format!(
                "{}x{},{}x{}",
                s.minimum.width, s.minimum.height, s.natural.width, s.natural.height
            )
        });
    rows.row("get_preferred_size fixed", value);
    rows.row(
        "hfw 0 fixed",
        pair(renderer.get_preferred_height_for_width(host, 0)),
    );
    renderer.set_fixed_size(-1, -1).unwrap();
    let zero = area(0, 0, 0, 0);
    let _ = renderer.render(host, zero, zero, CellRendererFlags::default());
    rows.row("render 0x0", "done".to_owned());
    let small = area(1, 1, 4, 4);
    let all = CellRendererFlags::SELECTED
        .union(CellRendererFlags::FOCUSED)
        .union(CellRendererFlags::INSENSITIVE);
    let _ = renderer.render(host, small, small, all);
    rows.row("render all flags", "done".to_owned());
}

fn state_rows(rows: &mut Rows, renderer: &CellRenderer, view: &TreeView) {
    rows.log.borrow_mut().clear();
    let flags = [
        ("none", CellRendererFlags::default()),
        ("selected", CellRendererFlags::SELECTED),
        ("prelit", CellRendererFlags::PRELIT),
        ("focused", CellRendererFlags::FOCUSED),
        ("insensitive", CellRendererFlags::INSENSITIVE),
        (
            "sel+prelit+focus",
            CellRendererFlags::SELECTED
                .union(CellRendererFlags::PRELIT)
                .union(CellRendererFlags::FOCUSED),
        ),
    ];
    for renderer_on in [true, false] {
        for host_on in [true, false] {
            renderer.set_sensitive(renderer_on).unwrap();
            view.widget().set_sensitive(host_on).unwrap();
            let host = CellRenderContext::for_widget(&view.widget()).unwrap();
            for (name, flag) in flags {
                let state = renderer.get_state(&host, flag).bits();
                let step = format!(
                    "get_state {name} renderer:{} host:{}",
                    u8::from(renderer_on),
                    u8::from(host_on)
                );
                rows.row(&step, format!("{state:#x}"));
            }
        }
    }
    view.widget().set_sensitive(true).unwrap();
    renderer.set_sensitive(true).unwrap();
}

fn activation(path: &str) -> CellActivation {
    let cell = area(0, 0, 100, 30);
    CellActivation {
        event: None,
        path: path.to_owned(),
        background_area: cell,
        cell_area: cell,
        flags: CellRendererFlags::default(),
    }
}

fn editor_rows(rows: &mut Rows, host: &CellRenderContext, scene: &Scene) {
    let log = rows.log.clone();
    let text = CellRendererText::new();
    text.set_class(Some(Rc::new(TextLog(log.clone()))));
    let renderer = text.renderer();
    let sink = log.clone();
    renderer.connect_editing_started(move |event| {
        note(&sink, format!("editing_started:{}:entry", event.path));
    });
    let sink = log.clone();
    renderer.connect_editing_canceled(move |()| note(&sink, "editing_canceled".to_owned()));
    let _placed = place_renderer(scene, &renderer, rows.state);
    text.set_text(Some("old")).unwrap();
    let start = |path: &str| renderer.start_editing(host, &activation(path)).unwrap();
    let shown = |editor: &Option<CellEditable>| {
        if editor.is_some() { "editable" } else { "null" }.to_owned()
    };
    let editor = start("1");
    rows.row("start inert", shown(&editor));
    text.set_editable(true).unwrap();
    let editor = start("1");
    rows.row("start", shown(&editor));
    renderer.stop_editing(false);
    rows.row("stop kept", "done".to_owned());
    renderer.stop_editing(true);
    rows.row("stop canceled when idle", "done".to_owned());
    let _ = start("2");
    renderer.stop_editing(true);
    rows.row("start then cancel", "done".to_owned());
    let editor = start("3").unwrap();
    editor.entry().set_text("new").unwrap();
    editor.editing_done();
    rows.row("editing done", "done".to_owned());
    let editor = start("4").unwrap();
    editor.entry().set_text("").unwrap();
    editor.editing_done();
    rows.row("editing done empty", "done".to_owned());
    let editor = start("5").unwrap();
    editor.set_editing_canceled(true);
    editor.editing_done();
    rows.row("editing done canceled", "done".to_owned());
    let editor = start("").unwrap();
    editor.editing_done();
    rows.row("editing done empty path", "done".to_owned());
}

fn toggle_rows(rows: &mut Rows, host: &CellRenderContext, scene: &Scene) {
    let toggle = CellRendererToggle::new();
    toggle.set_class(Some(Rc::new(ToggleLog(rows.log.clone()))));
    let renderer = toggle.renderer();
    let _placed = place_renderer(scene, &renderer, rows.state);
    let notes = CellNotes::watch(&renderer);
    let act = |path: &str| {
        let cell = area(0, 0, 40, 20);
        let activation = CellActivation {
            event: None,
            path: path.to_owned(),
            background_area: cell,
            cell_area: cell,
            flags: CellRendererFlags::default(),
        };
        u8::from(renderer.activate(host, &activation).unwrap_or(false))
    };
    rows.log.borrow_mut().clear();
    rows.row("activate default", act("0").to_string());
    toggle.set_activatable(false).unwrap();
    rows.row("activate unactivatable", format!("{} mode:0", act("1")));
    toggle.set_activatable(true).unwrap();
    rows.row("activate empty path", act("").to_string());
    let mode = |m| renderer.set_property("mode", CellValue::Mode(m)).unwrap();
    mode(CellRendererMode::Inert);
    rows.row("activate inert activatable", act("2").to_string());
    mode(CellRendererMode::Activatable);
    rows.row(
        "active after activations",
        u8::from(toggle.get_active()).to_string(),
    );
    notes.take();
    type Get = fn(&CellRendererToggle) -> bool;
    type Set = fn(&CellRendererToggle, bool) -> Result<(), CellRendererError>;
    let flags: [(&str, Get, Set); 3] = [
        (
            "active",
            CellRendererToggle::get_active,
            CellRendererToggle::set_active,
        ),
        (
            "activatable",
            CellRendererToggle::get_activatable,
            CellRendererToggle::set_activatable,
        ),
        (
            "radio",
            CellRendererToggle::get_radio,
            CellRendererToggle::set_radio,
        ),
    ];
    for (name, get, set) in flags {
        let default = get(&toggle);
        let mut out = vec![u8::from(default).to_string()];
        for value in [!default, !default, default] {
            set(&toggle, value).unwrap();
            out.push(format!("{}{}", u8::from(get(&toggle)), notes.take()));
        }
        rows.log.borrow_mut().clear();
        rows.row(name, out.join(" "));
    }
    let mode = match renderer.get_property("mode") {
        Ok(CellValue::Mode(mode)) => mode as i32,
        other => panic!("mode: {other:?}"),
    };
    rows.row("mode after activatable flips", mode.to_string());
}

fn class_renderer(class: &str, log: &Log) -> CellRenderer {
    match class {
        "legacy" => CellRenderer::new(Rc::new(Legacy(log.clone()))),
        _ => CellRenderer::new(Rc::new(Modern(log.clone()))),
    }
}

fn sweep(title: &'static str, groups: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let view = TreeView::new().unwrap();
        let widget = view.widget();
        let _host = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
        let host = CellRenderContext::for_widget(&widget).unwrap();
        let mut sweep = Sweep::new(title);
        for state in STATES {
            for group in groups {
                let log: Log = Rc::default();
                let class = group.split(':').next().unwrap();
                let mut rows = Rows {
                    class,
                    state,
                    log: log.clone(),
                    out: Vec::new(),
                };
                match *group {
                    "legacy:sizes" | "modern:sizes" => {
                        let renderer = class_renderer(class, &log);
                        let _placed = place_renderer(&scene, &renderer, state);
                        size_rows(&mut rows, &renderer, &host);
                    }
                    "legacy:states" => {
                        let renderer = class_renderer(class, &log);
                        let _placed = place_renderer(&scene, &renderer, state);
                        state_rows(&mut rows, &renderer, &view);
                    }
                    "editor" => editor_rows(&mut rows, &host, &scene),
                    _ => toggle_rows(&mut rows, &host, &scene),
                }
                for (key, got) in rows.out {
                    let want = table.want(&key);
                    if want == ALIGNED_ABORT {
                        continue;
                    }
                    sweep.check(&key, state, got.as_str(), want);
                }
            }
        }
        sweep.finish();
    });
}

#[test]
fn renderer_size_calls_take_zero_tiny_and_huge_inputs_like_gtk() {
    sweep("renderer size edges", &["legacy:sizes", "modern:sizes"]);
}

#[test]
fn renderer_get_state_combines_renderer_host_and_flags_like_gtk() {
    sweep("renderer get_state", &["legacy:states"]);
}

#[test]
fn text_renderer_editing_methods_and_edited_run_like_gtk() {
    sweep("text renderer editing", &["editor"]);
}

#[test]
fn toggle_renderer_toggled_and_accessors_follow_gtk() {
    sweep("toggle renderer", &["toggle"]);
}

#[test]
fn custom_renderer_class_editing_methods_run_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let view = TreeView::new().unwrap();
        let widget = view.widget();
        let _host = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
        let host = CellRenderContext::for_widget(&widget).unwrap();
        let mut sweep = Sweep::new("custom class editing methods");
        for state in STATES {
            let log: Log = Rc::default();
            let renderer = CellRenderer::new(Rc::new(Editing(log.clone())));
            let _placed = place_renderer(&scene, &renderer, state);
            let mut rows = Rows {
                class: "editor",
                state,
                log,
                out: Vec::new(),
            };
            let start = |path: &str| renderer.start_editing(&host, &activation(path)).unwrap();
            let shown = |e: Option<CellEditable>| if e.is_some() { "editable" } else { "null" };
            rows.row("start inert", shown(start("1")).to_owned());
            renderer
                .set_property("mode", CellValue::Mode(CellRendererMode::Editable))
                .unwrap();
            rows.row("start", shown(start("1")).to_owned());
            renderer.stop_editing(false);
            rows.row("stop kept", "done".to_owned());
            renderer.stop_editing(true);
            rows.row("stop canceled when idle", "done".to_owned());
            let _ = start("2");
            renderer.stop_editing(true);
            rows.row("start then cancel", "done".to_owned());
            for (key, got) in rows.out {
                sweep.check(&key, state, got.as_str(), table.want(&key));
            }
        }
        sweep.finish();
    });
}
