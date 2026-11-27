//! Module: hex_toolkit.tests.verify_gtk.k06.area_event
//! Purpose: Drive GtkCellArea event, activate and render like GTK 3.24 with fixed-size cells:
//! button presses on an inert, an activatable and an editable cell and on the gap (button 1,
//! button 3, a double click, a release), a key press, activate with and without a focus cell
//! (edit-only too), and render with and without focus drawing or a hidden cell.
//! Created: 2026-11-23
//! Architecture: probes/area_event.out (V/probes/gtk-k06/area_event.c). Cells: l (logging
//! renderer 20x10, start), g (toggle 16x16, start), t (editable text 30x12, end); spacing 4,
//! unfixed packing, area 120x30. Each row: the call's result and the signals and render
//! calls it caused.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_area::{CellArea, CellAreaBox, CellAreaContext, CellAreaError};
use hex_toolkit::cell_renderer::{
    CellActivation, CellPaint, CellRenderContext, CellRenderer, CellRendererClass,
    CellRendererError, CellRendererFlags, CellRendererText, CellRendererToggle,
};
use hex_toolkit::column_store::{ColumnListStore, ColumnType, ColumnValue};
use hex_toolkit::gdk_event::{
    GdkEvent, GdkEventPayload, GdkEventPoint, GdkEventType, GdkPointerEvent,
};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/area_event.out");
const KEY_FIELDS: usize = 1;
const KEY_SPACE: u32 = 0x20;
const ROW_Y: f64 = 15.0;

type Log = Rc<RefCell<Vec<String>>>;

fn take(log: &Log) -> String {
    format!("[{}]", std::mem::take(&mut *log.borrow_mut()).join(","))
}

fn rect(rect: PixelRect) -> String {
    format!(
        "{},{},{},{}",
        rect.x(),
        rect.y(),
        rect.width(),
        rect.height()
    )
}

struct LogCell(Log);

impl CellRendererClass for LogCell {
    fn render(
        &self,
        _renderer: &CellRenderer,
        _context: &CellRenderContext,
        a: &CellActivation,
    ) -> Result<CellPaint, CellRendererError> {
        self.0.borrow_mut().push(format!(
            "render l:{}:{}:{:#x}",
            rect(a.background_area),
            rect(a.cell_area),
            a.flags.bits()
        ));
        Ok(CellPaint::default())
    }
}

fn button(kind: GdkEventType, number: u32, x: f64) -> GdkEvent {
    let mut event = GdkEvent::new(kind);
    let pointer = GdkPointerEvent {
        position: GdkEventPoint { x, y: ROW_Y },
        ..GdkPointerEvent::default()
    };
    event
        .set_payload(GdkEventPayload::Button {
            pointer,
            button: number,
        })
        .unwrap();
    event
}

fn key(keyval: u32) -> GdkEvent {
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

struct Setup {
    area: CellArea,
    context: CellAreaContext,
    l: CellRenderer,
    g: CellRenderer,
    log: Log,
}

fn setup(host: &CellRenderContext) -> Setup {
    let log: Log = Rc::default();
    let boxed = CellAreaBox::new().unwrap();
    boxed.set_spacing(4);
    let area = boxed.area();
    let l = CellRenderer::new(Rc::new(LogCell(log.clone())));
    l.set_fixed_size(20, 10).unwrap();
    let toggle = CellRendererToggle::new();
    let g = toggle.renderer();
    g.set_fixed_size(16, 16).unwrap();
    let text = CellRendererText::new();
    text.set_editable(true).unwrap();
    let t = text.renderer();
    t.set_fixed_size(30, 12).unwrap();
    boxed.pack_start(&l, false, false, false).unwrap();
    boxed.pack_start(&g, false, false, false).unwrap();
    boxed.pack_end(&t, false, false, false).unwrap();
    let sink = log.clone();
    toggle.connect_toggled(move |e| sink.borrow_mut().push(format!("toggled:{}", e.path)));
    let sink = log.clone();
    t.connect_editing_started(move |e| {
        sink.borrow_mut()
            .push(format!("editing-started:{}", e.path))
    });
    let sink = log.clone();
    area.connect_add_editable(move |add| {
        let path = add.path.clone().unwrap_or_default();
        sink.borrow_mut()
            .push(format!("add-editable:{path}:{}", rect(add.cell)));
    });
    let (sink, ids) = (log.clone(), [(l.id(), "l"), (g.id(), "g"), (t.id(), "t")]);
    area.connect_focus_changed(move |change| {
        let name = change.renderer.as_ref().map_or("null", |r| {
            ids.iter()
                .find(|(id, _)| *id == r.id())
                .map_or("?", |(_, name)| name)
        });
        sink.borrow_mut().push(format!("focus-changed:{name}"));
    });
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    let iter = store
        .insert_with_values(-1, &[(0, ColumnValue::String(Some("x".to_owned())))])
        .unwrap();
    area.apply_attributes(store.model(), &iter, false, false)
        .unwrap();
    let context = area.create_context();
    let _ = area.get_preferred_width(&context, host);
    let _ = area.get_preferred_height(&context, host);
    context.allocate(120, 30);
    take(&log);
    Setup {
        area,
        context,
        l,
        g,
        log,
    }
}

/// GTK's activate and event return TRUE after warning that an unadopted editor "fired in the
/// dark"; HexTk reports that editor as EditorNotAdopted after the same signals.
fn handled(result: Result<bool, CellAreaError>) -> u8 {
    u8::from(matches!(
        result,
        Ok(true) | Err(CellAreaError::EditorNotAdopted)
    ))
}

fn rows(s: &Setup, host: &CellRenderContext) -> Vec<(String, String)> {
    let bounds = PixelRect::new(0, 0, 120, 30).unwrap();
    let flags = CellRendererFlags::default();
    let mut rows = Vec::new();
    let presses = [
        ("press 1 on l", GdkEventType::ButtonPress, 1, 5.0),
        ("press 1 on g", GdkEventType::ButtonPress, 1, 30.0),
        ("press 3 on g", GdkEventType::ButtonPress, 3, 30.0),
        (
            "double press on g",
            GdkEventType::DoubleButtonPress,
            1,
            30.0,
        ),
        ("release on g", GdkEventType::ButtonRelease, 1, 30.0),
        ("press 1 on gap", GdkEventType::ButtonPress, 1, 60.0),
        ("press 1 on t", GdkEventType::ButtonPress, 1, 100.0),
    ];
    for (name, kind, number, x) in presses {
        let result = s
            .area
            .event(&s.context, host, &button(kind, number, x), bounds, flags);
        rows.push((
            name.to_owned(),
            format!("{}|{}", handled(result), take(&s.log)),
        ));
        let _ = s.area.stop_editing(true);
        take(&s.log);
    }
    let result = s
        .area
        .event(&s.context, host, &key(KEY_SPACE), bounds, flags);
    rows.push((
        "key space".to_owned(),
        format!("{}|{}", handled(result), take(&s.log)),
    ));
    s.area.set_focus_cell(None);
    take(&s.log);
    for (name, focus, edit_only) in [
        ("activate no focus", false, false),
        ("activate edit only", false, true),
        ("activate focus g", true, false),
        ("activate focus g edit only", true, true),
    ] {
        if focus && s.area.get_focus_cell().is_none() {
            s.area.set_focus_cell(Some(&s.g));
            take(&s.log);
        }
        let result = s.area.activate(&s.context, host, bounds, flags, edit_only);
        rows.push((
            name.to_owned(),
            format!("{}|{}", handled(result), take(&s.log)),
        ));
        if !focus {
            let _ = s.area.stop_editing(true);
            take(&s.log);
        }
    }
    let background = PixelRect::new(0, 0, 124, 34).unwrap();
    let _ = s.area.render(
        &s.context,
        host,
        bounds,
        background,
        CellRendererFlags::SELECTED,
        false,
    );
    rows.push(("render".to_owned(), format!("done|{}", take(&s.log))));
    let focus = match s.area.get_focus_cell() {
        Some(cell) if cell.id() == s.g.id() => "g",
        Some(cell) if cell.id() == s.l.id() => "l",
        Some(_) => "t",
        None => "null",
    };
    let state = format!("{focus},{}|[]", u8::from(s.area.is_activatable()));
    rows.push(("render state".to_owned(), state));
    let _ = s.area.render(
        &s.context,
        host,
        bounds,
        background,
        CellRendererFlags::FOCUSED,
        true,
    );
    rows.push((
        "render focused".to_owned(),
        format!("done|{}", take(&s.log)),
    ));
    s.l.set_visible(false).unwrap();
    let _ = s.area.render(
        &s.context,
        host,
        bounds,
        background,
        CellRendererFlags::default(),
        false,
    );
    rows.push((
        "render l hidden".to_owned(),
        format!("done|{}", take(&s.log)),
    ));
    rows
}

fn check(title: &'static str, select: fn(&str) -> bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let view = TreeView::new().unwrap();
        let widget = view.widget();
        let _host = scene.place(&OwnedWidget::new(view), Phase::Mapped);
        let host = CellRenderContext::for_widget(&widget).unwrap();
        let s = setup(&host);
        let mut sweep = Sweep::new(title);
        for (step, got) in rows(&s, &host).into_iter().filter(|(step, _)| select(step)) {
            sweep.check(&step, "area", got.as_str(), table.want(&step));
        }
        sweep.finish();
    });
}

#[test]
fn cell_area_button_and_key_events_reach_the_cells_like_gtk() {
    check("cell area events", |step| {
        step.contains("press") || step.starts_with("release") || step.starts_with("key")
    });
}

#[test]
fn cell_area_activate_uses_the_focus_cell_or_the_first_eligible_one_like_gtk() {
    check("cell area activate", |step| step.starts_with("activate"));
}

#[test]
fn cell_area_render_passes_the_flags_to_every_cell_like_gtk() {
    check("cell area render", |step| step.starts_with("render"));
}
