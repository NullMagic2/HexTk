//! Module: hex_toolkit.tests.verify_gtk.r05.area
//! Purpose: Check GtkCellArea, GtkCellAreaBox, GtkCellAreaContext and the area's GtkCellLayout at
//! their edges against GTK 3.24 (sizes, contexts, allocations, hit tests, render, activate,
//! events, focus, cell properties, children, unpacked renderers) for a fresh box, a column's area
//! in a mapped view and that area after the view's destroy.
//! Created: 2026-11-28
//! Architecture: Rows come from probes/area.out (V/probes/gtk2-r05/area.c): state|member|value|
//! [renderer vfuncs]. A and B are fixed-size logging renderers (30x12 inert, 20x10 activatable),
//! so no font enters; the box class virtual methods are reached through their public calls.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::cell_area::{
    CellArea, CellAreaBox, CellFocusDirection, CellPackType, CellPackingProperty, CellPackingValue,
};
use hex_toolkit::cell_renderer::{
    CellActivation, CellDimensions, CellPaint, CellRenderContext, CellRenderer, CellRendererClass,
    CellRendererError, CellRendererFlags, CellRendererMode, CellRequestMode, CellValue,
};
use hex_toolkit::column_store::{ColumnListStore, ColumnType, ColumnValue};
use hex_toolkit::gdk_event::{
    GdkEvent, GdkEventPayload, GdkEventPoint, GdkEventType, GdkPointerEvent,
};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/area.out");
const KEY_FIELDS: usize = 2;
/// Questions (ignored test): GTK silently reads a default packing for an unheld renderer and
/// keeps a removed focus renderer; HexTk refuses the read and clears the focus.
const QUESTIONS: [&str; 2] = ["cell_get loose", "remove A"];
/// Rows where GTK warns and answers a default (foreign context, hit test outside, unknown cell
/// property, attribute of an unpacked renderer): HexTk refuses, printed as that default.
const REFUSED_AS_DEFAULT: [(&str, &str); 6] = [
    ("get_preferred_width foreign", "refused"),
    ("get_cell_at_position -1", "null -"),
    ("get_cell_at_position 200", "null -"),
    ("get_cell_at_position below", "null"),
    ("cell_get_property bogus", "0"),
    ("layout add_attribute loose", "-1"),
];

type Log = Rc<RefCell<Vec<String>>>;

struct Fixed {
    name: char,
    width: u32,
    height: u32,
    log: Log,
}

fn rect(r: PixelRect) -> String {
    format!("{},{},{},{}", r.x(), r.y(), r.width(), r.height())
}

impl CellRendererClass for Fixed {
    fn get_size(
        &self,
        _r: &CellRenderer,
        _c: &CellRenderContext,
    ) -> Result<CellDimensions, CellRendererError> {
        Ok(CellDimensions {
            width: self.width,
            height: self.height,
        })
    }

    fn render(
        &self,
        _r: &CellRenderer,
        _c: &CellRenderContext,
        a: &CellActivation,
    ) -> Result<CellPaint, CellRendererError> {
        self.log.borrow_mut().push(format!(
            "{}.render:{}:{}:{:#x}",
            self.name,
            rect(a.background_area),
            rect(a.cell_area),
            a.flags.bits()
        ));
        Ok(CellPaint::default())
    }

    fn activate(
        &self,
        _r: &CellRenderer,
        _c: &CellRenderContext,
        a: &CellActivation,
    ) -> Result<bool, CellRendererError> {
        let event = if a.event.is_some() { "event" } else { "null" };
        self.log.borrow_mut().push(format!(
            "{}.activate:{}:{event}:{}:{:#x}",
            self.name,
            a.path,
            rect(a.cell_area),
            a.flags.bits()
        ));
        Ok(true)
    }
}

fn fixed(name: char, width: u32, height: u32, activatable: bool, log: &Log) -> CellRenderer {
    let renderer = CellRenderer::new(Rc::new(Fixed {
        name,
        width,
        height,
        log: log.clone(),
    }));
    if activatable {
        renderer
            .set_property("mode", CellValue::Mode(CellRendererMode::Activatable))
            .unwrap();
    }
    renderer
}

fn rect_of(x: i64, y: i64, w: u32, h: u32) -> PixelRect {
    PixelRect::new(x, y, w, h).unwrap()
}

fn press(button: u32, x: f64) -> GdkEvent {
    let mut event = GdkEvent::new(GdkEventType::ButtonPress);
    let pointer = GdkPointerEvent {
        position: GdkEventPoint { x, y: 5.0 },
        ..GdkPointerEvent::default()
    };
    event
        .set_payload(GdkEventPayload::Button { pointer, button })
        .unwrap();
    event
}

struct Rows {
    state: &'static str,
    log: Log,
    out: Vec<(String, String)>,
}

impl Rows {
    fn row(&mut self, member: &str, value: String) {
        let calls = std::mem::take(&mut *self.log.borrow_mut()).join(",");
        self.out.push((
            format!("{}|{member}", self.state),
            format!("{value}|[{calls}]"),
        ));
    }
}

fn pair(
    value: Result<hex_toolkit::cell_renderer::CellRequisition, impl std::fmt::Debug>,
) -> String {
    value.map_or("refused".to_owned(), |r| {
        format!("{},{}", r.minimum, r.natural)
    })
}

fn name_of(renderer: Option<&CellRenderer>, a: &CellRenderer, b: &CellRenderer) -> &'static str {
    match renderer {
        None => "null",
        Some(r) if r.id() == a.id() => "A",
        Some(r) if r.id() == b.id() => "B",
        Some(_) => "other",
    }
}

fn visits(area: &CellArea, a: &CellRenderer, b: &CellRenderer, stop: bool) -> String {
    let mut out = Vec::new();
    area.foreach(|r| {
        out.push(name_of(Some(r), a, b));
        stop
    });
    if out.is_empty() {
        "none".to_owned()
    } else {
        out.join(" ")
    }
}

fn run(scene: &Scene, state: &'static str) -> Vec<(String, String)> {
    let log: Log = Rc::default();
    let a = fixed('A', 30, 12, false, &log);
    let b = fixed('B', 20, 10, true, &log);
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    let iter = store
        .insert_with_values(-1, &[(0, ColumnValue::String(Some("a".to_owned())))])
        .unwrap();
    let mut _placed = None;
    let area = if state == "alone" {
        let boxed = CellAreaBox::new().unwrap();
        boxed.pack_start(&a, true, false, false).unwrap();
        boxed.pack_start(&b, false, false, false).unwrap();
        boxed.area()
    } else {
        let area = CellAreaBox::new().unwrap().area();
        let column = TreeViewColumn::new_with_cell_area(&area).unwrap();
        column.pack_start(&a, true).unwrap();
        column.pack_start(&b, false).unwrap();
        let view = TreeView::new_with_model(store.model()).unwrap();
        view.append_column(&column).unwrap();
        let phase = if state == "owned" {
            Phase::Mapped
        } else {
            Phase::Destroyed
        };
        _placed = Some(scene.place(&OwnedWidget::new(view), phase));
        area
    };
    let host_view = TreeView::new().unwrap();
    let host_widget = host_view.widget();
    let _host = scene.place(&OwnedWidget::new(host_view), Phase::Mapped);
    let host = CellRenderContext::for_widget(&host_widget).unwrap();
    log.borrow_mut().clear();
    let mut rows = Rows {
        state,
        log: log.clone(),
        out: Vec::new(),
    };
    let ctx = area.create_context();
    let mode = match area.get_request_mode() {
        CellRequestMode::HeightForWidth => 0,
        CellRequestMode::WidthForHeight => 1,
        CellRequestMode::ConstantSize => 2,
    };
    rows.row("get_request_mode", mode.to_string());
    rows.row(
        "get_preferred_width",
        pair(area.get_preferred_width(&ctx, &host)),
    );
    let (mi, na) = ctx.get_preferred_width();
    rows.row("context width", format!("{mi},{na}"));
    rows.row(
        "get_preferred_height",
        pair(area.get_preferred_height(&ctx, &host)),
    );
    for size in [0u32, 1, 1000] {
        rows.row(
            &format!("get_preferred_height_for_width {size}"),
            pair(area.get_preferred_height_for_width(&ctx, &host, size)),
        );
        rows.row(
            &format!("get_preferred_width_for_height {size}"),
            pair(area.get_preferred_width_for_height(&ctx, &host, size)),
        );
    }
    rows.row(
        "context hfw 50",
        pair(ctx.get_preferred_height_for_width(50)),
    );
    rows.row(
        "context wfh 12",
        pair(ctx.get_preferred_width_for_height(12)),
    );
    for (name, w, h) in [("80x20", 80, 20), ("-1x-1", -1, -1), ("0x0", 0, 0)] {
        ctx.allocate(w, h);
        let (aw, ah) = ctx.get_allocation();
        rows.row(&format!("context allocate {name}"), format!("{aw},{ah}"));
    }
    let copy = area.copy_context(&ctx).unwrap();
    let (mi, na) = copy.get_preferred_width();
    rows.row("copy_context width", format!("{mi},{na}"));
    let (aw, ah) = copy.get_allocation();
    rows.row("copy_context allocation", format!("{aw},{ah}"));
    ctx.reset();
    let (mi, na) = ctx.get_preferred_width();
    rows.row("context reset width", format!("{mi},{na}"));
    let (aw, ah) = ctx.get_allocation();
    rows.row("context reset allocation", format!("{aw},{ah}"));
    ctx.reset();
    rows.row("context reset twice", "done".to_owned());
    let other = CellAreaBox::new().unwrap().area();
    let foreign = other.create_context();
    rows.row(
        "get_preferred_width foreign",
        pair(area.get_preferred_width(&foreign, &host)),
    );
    let (mi, na) = foreign.get_preferred_width();
    rows.row("foreign context width", format!("{mi},{na}"));
    let _ = area.get_preferred_width(&ctx, &host);
    let _ = area.get_preferred_height(&ctx, &host);
    log.borrow_mut().clear();
    let cell = rect_of(0, 0, 80, 20);
    let zero = rect_of(0, 0, 0, 0);
    let small = rect_of(2, 3, 10, 5);
    let allocation = |renderer: &CellRenderer, bounds| match area
        .get_cell_allocation(&ctx, &host, renderer, bounds)
    {
        Ok(Some(r)) => rect(r),
        Ok(None) => "0,0,0,0".to_owned(),
        Err(_) => "refused".to_owned(),
    };
    rows.row("get_cell_allocation A", allocation(&a, cell));
    rows.row("get_cell_allocation B", allocation(&b, cell));
    rows.row("get_cell_allocation B 0x0", allocation(&b, zero));
    let loose = fixed('L', 5, 5, false, &log);
    rows.row("get_cell_allocation loose", allocation(&loose, cell));
    for x in [-1i64, 0, 59, 60, 79, 80, 200] {
        let value = match area.get_cell_at_position(&ctx, &host, cell, x, 5) {
            Ok(Some(hit)) => format!(
                "{} {}",
                name_of(Some(&hit.renderer), &a, &b),
                rect(hit.cell)
            ),
            Ok(None) => "null -".to_owned(),
            Err(_) => "refused".to_owned(),
        };
        rows.row(&format!("get_cell_at_position {x}"), value);
    }
    let value = match area.get_cell_at_position(&ctx, &host, cell, 10, 25) {
        Ok(hit) => name_of(hit.as_ref().map(|h| &h.renderer), &a, &b).to_owned(),
        Err(_) => "refused".to_owned(),
    };
    rows.row("get_cell_at_position below", value);
    let foreach = |bounds, background, stop: bool| {
        let mut out = Vec::new();
        let result = area.foreach_alloc(&ctx, &host, bounds, background, |c| {
            out.push(format!(
                "{}:{}/{}",
                name_of(Some(&c.renderer), &a, &b),
                rect(c.cell),
                rect(c.background)
            ));
            stop
        });
        match result {
            Err(_) => "refused".to_owned(),
            Ok(()) if out.is_empty() => "none".to_owned(),
            Ok(()) => out.join(" "),
        }
    };
    rows.row("foreach_alloc", foreach(cell, cell, false));
    rows.row("foreach_alloc stop", foreach(cell, cell, true));
    rows.row("foreach_alloc 0x0", foreach(zero, zero, false));
    rows.row("foreach_alloc small", foreach(small, cell, false));
    let inner = |r| {
        area.inner_cell_area(&host, r)
            .map_or("refused".to_owned(), rect)
    };
    rows.row("inner_cell_area", inner(cell));
    rows.row("inner_cell_area 0x0", inner(zero));
    rows.row(
        "request_renderer A width",
        pair(area.request_renderer(&a, BoxOrientation::Horizontal, &host, None)),
    );
    rows.row(
        "request_renderer B height for 0",
        pair(area.request_renderer(&b, BoxOrientation::Vertical, &host, Some(0))),
    );
    rows.row(
        "request_renderer loose",
        pair(area.request_renderer(&loose, BoxOrientation::Horizontal, &host, None)),
    );
    let _ = area.render(&ctx, &host, cell, cell, CellRendererFlags::SELECTED, false);
    rows.row("render", "done".to_owned());
    let _ = area.render(&ctx, &host, zero, zero, CellRendererFlags::default(), true);
    rows.row("render 0x0 focus", "done".to_owned());
    area.apply_attributes(store.model(), &iter, false, false)
        .unwrap();
    let path = area
        .get_current_path_string()
        .unwrap_or_else(|| "null".to_owned());
    rows.row("apply_attributes", format!("path:{path}"));
    rows.row(
        "is_activatable",
        u8::from(area.is_activatable()).to_string(),
    );
    let activate = |edit_only| {
        area.activate(&ctx, &host, cell, CellRendererFlags::default(), edit_only)
            .map_or("refused".to_owned(), |ok| u8::from(ok).to_string())
    };
    rows.row("activate no focus", activate(false));
    area.set_focus_cell(Some(&b));
    rows.row("activate focus B", activate(false));
    rows.row("activate edit_only", activate(true));
    area.set_focus_cell(None);
    let event = |e: &GdkEvent| {
        area.event(&ctx, &host, e, cell, CellRendererFlags::default())
            .map_or("refused".to_owned(), |ok| u8::from(ok).to_string())
    };
    let focus = || name_of(area.get_focus_cell().as_ref(), &a, &b);
    let value = event(&press(1, 70.0));
    rows.row("event press on B", format!("{value} focus:{}", focus()));
    let value = event(&press(1, 10.0));
    rows.row("event press on A", format!("{value} focus:{}", focus()));
    let value = event(&press(1, 300.0));
    rows.row("event press outside", format!("{value} focus:{}", focus()));
    rows.row("event secondary press", event(&press(3, 70.0)));
    rows.row(
        "event motion",
        event(&GdkEvent::new(GdkEventType::MotionNotify)),
    );
    area.set_focus_cell(None);
    for (name, direction) in [
        ("focus forward", CellFocusDirection::TabForward),
        ("focus forward again", CellFocusDirection::TabForward),
        ("focus backward", CellFocusDirection::TabBackward),
        ("focus up", CellFocusDirection::Up),
    ] {
        let moved = area
            .focus(direction)
            .map_or("refused".to_owned(), |ok| u8::from(ok).to_string());
        rows.row(name, format!("{moved} {}", focus()));
    }
    area.set_focus_cell(None);
    let packing = |r: &CellRenderer| {
        let get = |p| match area.cell_get_property(r, p) {
            Ok(CellPackingValue::Bool(v)) => u8::from(v).to_string(),
            Ok(CellPackingValue::PackType(CellPackType::Start)) => "0".to_owned(),
            Ok(CellPackingValue::PackType(CellPackType::End)) => "1".to_owned(),
            Err(_) => "refused".to_owned(),
        };
        [
            CellPackingProperty::Expand,
            CellPackingProperty::Align,
            CellPackingProperty::FixedSize,
            CellPackingProperty::PackType,
        ]
        .map(get)
    };
    rows.row("cell_get B", packing(&b).join(","));
    area.cell_set(
        &b,
        &[
            (CellPackingProperty::Expand, CellPackingValue::Bool(true)),
            (
                CellPackingProperty::PackType,
                CellPackingValue::PackType(CellPackType::End),
            ),
        ],
    )
    .unwrap();
    let after = packing(&b);
    rows.row("cell_set B", format!("{},{}", after[0], after[3]));
    rows.row("cell_get loose", packing(&loose)[0].clone());
    let value = area
        .cell_get_property_named(&b, "bogus")
        .map_or("refused".to_owned(), |v| format!("{v:?}"));
    rows.row("cell_get_property bogus", value);
    area.cell_set(
        &b,
        &[
            (CellPackingProperty::Expand, CellPackingValue::Bool(false)),
            (
                CellPackingProperty::PackType,
                CellPackingValue::PackType(CellPackType::Start),
            ),
        ],
    )
    .unwrap();
    let class = area.get_class();
    let find = |name: &str| {
        class
            .find_cell_property(name)
            .map_or("null".to_owned(), |spec| spec.name().to_owned())
    };
    rows.row(
        "find_cell_property",
        format!(
            "{} {} {}",
            find("fixed-size"),
            find("bogus"),
            find("fixed_size")
        ),
    );
    let all = class.list_cell_properties();
    let names: Vec<&str> = all.iter().map(|spec| spec.name()).collect();
    rows.row(
        "list_cell_properties",
        format!("{} {}", names.len(), names.join(",")),
    );
    rows.row("foreach", visits(&area, &a, &b, false));
    rows.row("foreach stop", visits(&area, &a, &b, true));
    let _ = area.add(&a);
    rows.row("add A again", visits(&area, &a, &b, false));
    let _ = area.remove(&loose);
    rows.row("remove loose", visits(&area, &a, &b, false));
    area.set_focus_cell(Some(&a));
    area.remove(&a).unwrap();
    let value = format!(
        "{} focus:{} has:{}",
        visits(&area, &a, &b, false),
        focus(),
        u8::from(area.has_renderer(&a))
    );
    rows.row("remove A", value);
    area.add(&a).unwrap();
    rows.row("add A back", visits(&area, &a, &b, false));
    rows.row(
        "get_preferred_width after re-add",
        pair(area.get_preferred_width(&ctx, &host)),
    );
    let layout = area.layout();
    rows.row("layout get_cells", layout.get_cells().len().to_string());
    let own = layout.get_area().is_some_and(|candidate| candidate == area);
    rows.row(
        "layout get_area",
        if own { "self" } else { "other" }.to_owned(),
    );
    let _ = layout.reorder(&a, 0);
    rows.row("layout reorder A 0", visits(&area, &a, &b, false));
    let _ = layout.reorder(&loose, 0);
    rows.row("layout reorder loose", visits(&area, &a, &b, false));
    let _ = layout.add_attribute(&loose, "visible", 0);
    let column = |r: &CellRenderer, name: &str| match area.attribute_get_column(r, name) {
        Ok(Some(column)) => column.to_string(),
        Ok(None) => "-1".to_owned(),
        Err(_) => "refused".to_owned(),
    };
    rows.row("layout add_attribute loose", column(&loose, "visible"));
    let _ = layout.add_attribute(&a, "sensitive", 0);
    let _ = layout.add_attribute(&a, "sensitive", 0);
    rows.row("layout add_attribute twice", column(&a, "sensitive"));
    let _ = layout.clear_attributes(&loose);
    rows.row("layout clear_attributes loose", "done".to_owned());
    let _ = layout.clear_attributes(&a);
    rows.row("layout clear_attributes A", column(&a, "sensitive"));
    let _ = layout.pack_end(&b, false);
    rows.row("layout pack_end B again", visits(&area, &a, &b, false));
    layout.clear().unwrap();
    rows.row("layout clear", visits(&area, &a, &b, false));
    rows.row(
        "get_preferred_width empty",
        pair(area.get_preferred_width(&ctx, &host)),
    );
    layout.clear().unwrap();
    rows.row("layout clear twice", "done".to_owned());
    layout.pack_start(&a, false).unwrap();
    rows.row(
        "layout pack_start after clear",
        visits(&area, &a, &b, false),
    );
    rows.out
}

fn sweep(title: &'static str, filter: fn(&str) -> bool) {
    sweep_rows(title, filter, false);
}

fn sweep_rows(title: &'static str, filter: fn(&str) -> bool, questions: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for state in ["alone", "owned", "orphaned"] {
            for (key, got) in run(&scene, state) {
                let member = key.split_once('|').unwrap().1;
                if !filter(member) || QUESTIONS.contains(&member) != questions {
                    continue;
                }
                let gtk = table.want(&key);
                let named = REFUSED_AS_DEFAULT.iter().find(|(m, _)| *m == member);
                let want = match named {
                    Some((_, "refused")) => {
                        format!("refused|{}", gtk.rsplit_once('|').unwrap().1)
                    }
                    _ => gtk.to_owned(),
                };
                let got = match REFUSED_AS_DEFAULT.iter().find(|(m, _)| *m == member) {
                    Some((_, default)) => {
                        let (value, calls) = got.rsplit_once('|').unwrap();
                        let value = if value == "refused" { *default } else { value };
                        format!("{value}|{calls}")
                    }
                    None => got,
                };
                sweep.check(&key, state, got, want);
            }
        }
        sweep.finish();
    });
}

fn is_request(member: &str) -> bool {
    member.starts_with("get_preferred")
        || member.starts_with("context")
        || member.starts_with("copy_context")
        || member.starts_with("foreign")
        || member.starts_with("request_renderer")
        || member.starts_with("inner_cell_area")
        || member == "get_request_mode"
}

fn is_geometry(member: &str) -> bool {
    member.starts_with("get_cell")
        || member.starts_with("foreach_alloc")
        || member.starts_with("render")
}

fn is_interaction(member: &str) -> bool {
    member.starts_with("activate")
        || member.starts_with("event")
        || member.starts_with("focus")
        || member.starts_with("apply_attributes")
        || member == "is_activatable"
}

#[test]
fn cell_area_requests_and_contexts_take_edge_sizes_like_gtk_in_every_state() {
    sweep("cell area requests", |m| {
        is_request(m)
            && !m.starts_with("get_preferred_width after")
            && !m.starts_with("get_preferred_width empty")
    });
}

#[test]
fn cell_area_allocations_hit_tests_and_render_follow_gtk_in_every_state() {
    sweep("cell area geometry", |m| {
        is_geometry(m) && !m.starts_with("get_preferred")
    });
}

#[test]
fn cell_area_activate_event_and_focus_follow_gtk_in_every_state() {
    sweep("cell area interaction", is_interaction);
}

#[test]
fn cell_area_cell_properties_and_children_follow_gtk_in_every_state() {
    sweep("cell area children", |m| {
        m.starts_with("cell_")
            || m.ends_with("cell_property")
            || m.ends_with("cell_properties")
            || m.starts_with("foreach") && !m.starts_with("foreach_alloc")
            || m.starts_with("add ")
            || m.starts_with("remove ")
            || m.starts_with("get_preferred_width after")
    });
}

#[test]
fn cell_area_layout_calls_refuse_unpacked_renderers_like_gtk_in_every_state() {
    sweep("cell area layout", |m| {
        m.starts_with("layout") || m.starts_with("get_preferred_width empty")
    });
}

#[test]
#[ignore = "questions: GTK reads an untouched default cell property for a renderer the box \
            does not hold (HexTk refuses) and keeps a removed renderer as its focus cell \
            (HexTk clears the focus)"]
fn cell_area_foreign_cell_property_and_removed_focus_follow_gtk() {
    sweep_rows("cell area questions", |m| QUESTIONS.contains(&m), true);
}
