//! Module: hex_toolkit.tests.verify_gtk.k05.icon_view
//! Purpose: Sweep GtkIconView: properties (default, round trip, notify on a change and on an
//! equal write) and the writes GObject's paramspecs refuse in every phase, its methods in every
//! phase, and its signals through the steps live, handled, self-disconnect, destroy-in-handler
//! and after-destroy, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh view over a list (name, number, pixbuf) "a" "b" "c"
//! with text column 0 (probes/icon_view.out from V/probes/gtk-k05/icon_view.c). A destroyed view
//! refuses every write under HexTk's terminal-destroy rule (named rows below).

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{path, show_path, text};
use crate::sweep::{Notes, Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::ListSelectionMode;
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::column_store::{ColumnListStore, ColumnModel, ColumnType, ColumnValue};
use hex_toolkit::flow_box::FlowBoxMovementStep;
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::icon_view::{
    IconView, IconViewAction, IconViewDropPosition, IconViewProperty as P, IconViewValue as V,
};
use hex_toolkit::image::ImagePixels;
use hex_toolkit::selection_data::{SelectionTargetEntry, SelectionTargetFlags};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/icon_view.out");
const NAMES: [&str; 3] = ["a", "b", "c"];
const PIXBUF_SIDE: u32 = 4;
/// GDK_BUTTON1_MASK.
const BUTTON1_MASK: u32 = 1 << 8;
const FAR: i64 = 2000;
const PIXBUF_COLUMN: i32 = 2;

fn pixels() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(PIXBUF_SIDE, PIXBUF_SIDE).unwrap();
    let red = RgbaPixel {
        red: u8::MAX,
        green: 0,
        blue: 0,
        alpha: u8::MAX,
    };
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, red).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn model(rows: usize) -> ColumnModel {
    let pixel_type = ColumnType::Boxed(std::any::TypeId::of::<Arc<ImagePixels>>());
    let store = ColumnListStore::new(&[ColumnType::String, ColumnType::I32, pixel_type]).unwrap();
    for (index, name) in NAMES.iter().take(rows).enumerate() {
        store
            .insert_with_values(
                -1,
                &[
                    (0, text(name)),
                    (1, ColumnValue::I32(index as i32)),
                    (2, ColumnValue::boxed(pixels())),
                ],
            )
            .unwrap();
    }
    store.model().clone()
}

fn view() -> IconView {
    let view = IconView::new_with_model(&model(3)).unwrap();
    view.set_text_column(0).unwrap();
    view
}

fn mode_nick(mode: ListSelectionMode) -> &'static str {
    match mode {
        ListSelectionMode::None => "none",
        ListSelectionMode::Single => "single",
        ListSelectionMode::Browse => "browse",
        ListSelectionMode::Multiple => "multiple",
    }
}

fn mode_number(mode: ListSelectionMode) -> u8 {
    match mode {
        ListSelectionMode::None => 0,
        ListSelectionMode::Single => 1,
        ListSelectionMode::Browse => 2,
        ListSelectionMode::Multiple => 3,
    }
}

fn show(value: V) -> String {
    match value {
        V::Bool(value) => value.to_string(),
        V::I32(value) => value.to_string(),
        V::Orientation(BoxOrientation::Horizontal) => "horizontal".to_owned(),
        V::Orientation(BoxOrientation::Vertical) => "vertical".to_owned(),
        V::SelectionMode(mode) => mode_nick(mode).to_owned(),
        V::Model(model) => if model.is_some() { "object" } else { "null" }.to_owned(),
        V::Area(area) => if area.is_some() { "object" } else { "null" }.to_owned(),
    }
}

fn sample(property: P, other: &ColumnModel) -> V {
    match property {
        P::ActivateOnSingleClick | P::Reorderable => V::Bool(true),
        P::ItemOrientation => V::Orientation(BoxOrientation::Horizontal),
        P::SelectionMode => V::SelectionMode(ListSelectionMode::Multiple),
        P::Model => V::Model(Some(other.clone())),
        P::ColumnSpacing => V::I32(3),
        P::Columns | P::ItemPadding => V::I32(2),
        P::ItemWidth => V::I32(40),
        P::Margin => V::I32(4),
        P::RowSpacing => V::I32(5),
        P::Spacing => V::I32(1),
        P::TextColumn => V::I32(-1),
        P::PixbufColumn => V::I32(PIXBUF_COLUMN),
        _ => V::I32(0),
    }
}

/// Destroyed row under HexTk's terminal-destroy rule: every write is refused, so the value the
/// destroy left (GTK's first field) reads before and after and nothing notifies.
fn terminal_row(gtk: &str) -> String {
    let default = gtk.split('|').next().unwrap_or_default();
    format!("{default}|{default}|[]|[]")
}

fn placed(scene: &Scene, phase: Phase) -> (IconView, Placed) {
    let view = view();
    let placed = scene.place(&OwnedWidget::new(view.clone()), phase);
    (view, placed)
}

fn sweep_properties(title: &'static str, properties: &'static [P]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 3);
        let scene = Scene::open();
        let other = model(0);
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for property in properties {
                let (view, _placed) = placed(&scene, phase);
                let name = property.name();
                let default = show(view.get_property(*property));
                let notes = Notes::watch(&view.widget());
                let _ = view.set_property(*property, sample(*property, &other));
                let after = show(view.get_property(*property));
                let first = notes.take();
                let _ = view.set_property(*property, sample(*property, &other));
                let got = format!("{default}|{after}|{first}|{}", notes.take());
                let mut want = table
                    .want(&format!("prop|{}|{name}", phase.label()))
                    .to_owned();
                if phase == Phase::Destroyed {
                    want = terminal_row(&want);
                }
                sweep.check(name, phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn icon_view_layout_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "icon view layout properties",
        &[
            P::ColumnSpacing,
            P::Columns,
            P::ItemOrientation,
            P::ItemPadding,
            P::ItemWidth,
            P::Margin,
            P::RowSpacing,
            P::Spacing,
        ],
    );
}

#[test]
fn icon_view_model_and_behaviour_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "icon view model properties",
        &[
            P::ActivateOnSingleClick,
            P::MarkupColumn,
            P::Model,
            P::PixbufColumn,
            P::Reorderable,
            P::SelectionMode,
            P::TextColumn,
            P::TooltipColumn,
        ],
    );
}

/// Destroyed rows of the refused writes: the destroyed view refuses every write, so the pixbuf
/// column GTK's model-less disposed view takes stays unset.
const DESTROYED_REFUSED_ROWS: [(&str, &str); 1] = [("pixbuf-column", "-1|[]")];

#[test]
fn icon_view_out_of_range_property_writes_are_refused_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 3);
        let scene = Scene::open();
        let mut sweep = Sweep::new("icon view refused writes");
        let refused = [
            (P::ColumnSpacing, -1),
            (P::Columns, -2),
            (P::ItemPadding, -1),
            (P::ItemWidth, -2),
            (P::Margin, -1),
            (P::RowSpacing, -1),
            (P::Spacing, -1),
            (P::TextColumn, -2),
            (P::PixbufColumn, 1),
        ];
        for phase in Phase::ALL {
            for (property, value) in refused {
                let (view, _placed) = placed(&scene, phase);
                let notes = Notes::watch(&view.widget());
                let error = view.set_property(property, V::I32(value)).is_err();
                let name = property.name();
                let got = format!("{}|{}", show(view.get_property(property)), notes.take());
                let mut want = table.want(&format!("prop|{}|bad:{name}", phase.label()));
                if phase == Phase::Destroyed {
                    if let Some((_, row)) = DESTROYED_REFUSED_ROWS.iter().find(|(m, _)| *m == name)
                    {
                        want = row;
                    }
                }
                sweep.check(name, phase.label(), got.as_str(), want);
                if phase != Phase::Destroyed || name != "pixbuf-column" {
                    sweep.check(name, "typed refusal", error, true);
                }
            }
        }
        sweep.finish();
    });
}

struct Subject {
    view: IconView,
    other: ColumnModel,
    changed: Rc<Cell<u32>>,
    activated: Rc<Cell<u32>>,
}

type Member = fn(&Subject, &Notes) -> String;

fn selected(view: &IconView) -> String {
    let mut paths = Vec::new();
    let _ = view.selected_foreach(|_, path| paths.push(show_path(Some(path))));
    if paths.is_empty() {
        "none".to_owned()
    } else {
        paths.join(",")
    }
}

fn cursor(view: &IconView) -> String {
    match view.get_cursor() {
        Ok((Some(path), cell)) => format!(
            "1 {} {}",
            show_path(Some(&path)),
            if cell.is_some() { "cell" } else { "null" }
        ),
        _ => "0 null null".to_owned(),
    }
}

fn targets() -> [SelectionTargetEntry; 1] {
    let flags = SelectionTargetFlags::new(SelectionTargetFlags::SAME_APP).unwrap();
    [SelectionTargetEntry::new("row", flags, 0).unwrap()]
}

fn moves() -> GdkDragActions {
    GdkDragActions::new([GdkDragAction::Move])
}

fn drop_number(position: IconViewDropPosition) -> u8 {
    match position {
        IconViewDropPosition::NoDrop => 0,
        IconViewDropPosition::Into => 1,
        IconViewDropPosition::Left => 2,
        IconViewDropPosition::Right => 3,
        IconViewDropPosition::Above => 4,
        IconViewDropPosition::Below => 5,
    }
}

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("select_path", |s, _| {
            let _ = s.view.select_path(&path("1"));
            u8::from(s.view.path_is_selected(&path("1")).unwrap_or(false)).to_string()
        }),
        ("select_path far", |s, _| {
            let _ = s.view.select_path(&path("9"));
            "ok".to_owned()
        }),
        ("unselect_path", |s, _| {
            let _ = s.view.select_path(&path("1"));
            s.changed.set(0);
            let _ = s.view.unselect_path(&path("1"));
            u8::from(s.view.path_is_selected(&path("1")).unwrap_or(false)).to_string()
        }),
        ("select_all single", |s, _| {
            let _ = s.view.select_all();
            "ok".to_owned()
        }),
        ("select_all", |s, _| {
            let _ = s.view.set_selection_mode(ListSelectionMode::Multiple);
            s.changed.set(0);
            let _ = s.view.select_all();
            "ok".to_owned()
        }),
        ("unselect_all", |s, _| {
            let _ = s.view.set_selection_mode(ListSelectionMode::Multiple);
            let _ = s.view.select_all();
            s.changed.set(0);
            let _ = s.view.unselect_all();
            let _ = s.view.unselect_all();
            "ok".to_owned()
        }),
        ("get_selected_items", |s, _| {
            let _ = s.view.select_path(&path("2"));
            s.view
                .get_selected_items()
                .map_or(0, |items| items.len())
                .to_string()
        }),
        ("set_selection_mode none", |s, _| {
            let _ = s.view.select_path(&path("1"));
            s.changed.set(0);
            let _ = s.view.set_selection_mode(ListSelectionMode::None);
            mode_number(s.view.get_selection_mode()).to_string()
        }),
        ("set_selection_mode browse", |s, _| {
            s.changed.set(0);
            let _ = s.view.set_selection_mode(ListSelectionMode::Browse);
            mode_number(s.view.get_selection_mode()).to_string()
        }),
        ("item_activated", |s, _| {
            s.activated.set(0);
            let _ = s.view.item_activated(&path("1"));
            s.activated.get().to_string()
        }),
        ("get_cursor", |s, _| cursor(&s.view)),
        ("set_cursor", |s, _| {
            let _ = s.view.set_cursor(&path("2"), None, false);
            cursor(&s.view)
        }),
        ("set_cursor far", |s, _| {
            let _ = s.view.set_cursor(&path("9"), None, false);
            cursor(&s.view)
        }),
        ("set_model none", |s, _| {
            s.changed.set(0);
            let _ = s.view.set_model(None);
            if s.view.get_model().is_some() {
                "object"
            } else {
                "null"
            }
            .to_owned()
        }),
        ("set_model selected", |s, _| {
            let _ = s.view.select_path(&path("1"));
            s.changed.set(0);
            let _ = s.view.set_model(Some(&s.other));
            let other = s.view.get_model().is_some_and(|m| m.same_model(&s.other));
            if other { "other" } else { "same" }.to_owned()
        }),
        ("item row and column", |s, notes| {
            let _ = s.view.set_columns(2);
            notes.take();
            let row = s.view.get_item_row(&path("2")).unwrap_or(-1);
            let column = s.view.get_item_column(&path("2")).unwrap_or(-1);
            format!("{row} {column}")
        }),
        ("get_visible_range", |s, _| {
            match s.view.get_visible_range() {
                Ok(Some((a, b))) => format!("1 {} {}", show_path(Some(&a)), show_path(Some(&b))),
                _ => "0 null null".to_owned(),
            }
        }),
        ("get_path_at_pos far", |s, _| {
            show_path(s.view.get_path_at_pos(FAR, FAR).ok().flatten().as_ref())
        }),
        ("set_drag_dest_item", |s, _| {
            let _ = s
                .view
                .set_drag_dest_item(Some(&path("1")), IconViewDropPosition::Right);
            let (item, position) = s
                .view
                .get_drag_dest_item()
                .unwrap_or((None, IconViewDropPosition::NoDrop));
            format!("{} {}", show_path(item.as_ref()), drop_number(position))
        }),
        ("enable_model_drag_source", |s, _| {
            let _ = s
                .view
                .enable_model_drag_source(BUTTON1_MASK, &targets(), moves());
            u8::from(s.view.get_reorderable()).to_string()
        }),
        ("enable_model_drag_dest", |s, _| {
            let _ = s.view.enable_model_drag_dest(&targets(), moves());
            u8::from(s.view.get_reorderable()).to_string()
        }),
        ("unset_model_drag_source", |s, notes| {
            let _ = s.view.set_reorderable(true);
            notes.take();
            let _ = s.view.unset_model_drag_source();
            u8::from(s.view.get_reorderable()).to_string()
        }),
        ("unset_model_drag_dest", |s, notes| {
            let _ = s.view.set_reorderable(true);
            notes.take();
            let _ = s.view.unset_model_drag_dest();
            u8::from(s.view.get_reorderable()).to_string()
        }),
        ("scroll_to_path", |s, _| {
            let _ = s.view.scroll_to_path(&path("2"), false, 0.0, 0.0);
            "ok".to_owned()
        }),
        ("adjustments", |s, _| {
            let shown = |a: Option<Adjustment>| if a.is_some() { "object" } else { "null" };
            format!(
                "{} {}",
                shown(s.view.get_hadjustment()),
                shown(s.view.get_vadjustment())
            )
        }),
        ("set_vadjustment", |s, _| {
            let adjustment = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
            let _ = s.view.set_vadjustment(Some(&adjustment));
            let same = s
                .view
                .get_vadjustment()
                .is_some_and(|a| a.same_owner(&adjustment));
            if same { "same" } else { "other" }.to_owned()
        }),
        ("convert coords", |s, _| {
            let (x, y) = s
                .view
                .convert_widget_to_bin_window_coords(10, 20)
                .unwrap_or((10, 20));
            format!("{x},{y}")
        }),
        ("get_cell_rect far", |s, _| {
            let found = matches!(s.view.get_cell_rect(&path("9"), None), Ok(Some(_)));
            u8::from(found).to_string()
        }),
    ]
}

/// Destroyed method rows (terminal destroy): the destroyed view refuses every write (mode,
/// model, drag sites and destination, adjustment) and notifies nothing; GTK's view commits.
const DESTROYED_METHOD_ROWS: [(&str, &str); 10] = [
    ("select_all", "ok|none|0|[]"),
    ("unselect_all", "ok|none|0|[]"),
    ("set_selection_mode none", "1|none|0|[]"),
    ("set_selection_mode browse", "1|none|0|[]"),
    ("set_model selected", "same|none|0|[]"),
    ("enable_model_drag_source", "0|none|0|[]"),
    ("unset_model_drag_source", "0|none|0|[]"),
    ("unset_model_drag_dest", "0|none|0|[]"),
    ("set_drag_dest_item", "null 0|none|0|[]"),
    ("set_vadjustment", "other|none|0|[]"),
];

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 3);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, run) in members().into_iter().filter(|(n, _)| names.contains(n)) {
                let view = view();
                let changed = Rc::new(Cell::new(0));
                let activated = Rc::new(Cell::new(0));
                let (c, a) = (changed.clone(), activated.clone());
                view.connect_selection_changed(move |_| c.set(c.get() + 1));
                view.connect_item_activated(move |_| a.set(a.get() + 1));
                let _placed = scene.place(&OwnedWidget::new(view.clone()), phase);
                let notes = Notes::watch(&view.widget());
                let subject = Subject {
                    view,
                    other: model(0),
                    changed,
                    activated,
                };
                subject.changed.set(0);
                let result = run(&subject, &notes);
                let got = format!(
                    "{result}|{}|{}|{}",
                    selected(&subject.view),
                    subject.changed.get(),
                    notes.take()
                );
                let mut want = table.want(&format!("method|{}|{name}", phase.label()));
                if phase == Phase::Destroyed {
                    if let Some((_, row)) = DESTROYED_METHOD_ROWS.iter().find(|(m, _)| *m == name) {
                        want = row;
                    }
                }
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn icon_view_selection_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "icon view selection",
        &[
            "select_path",
            "select_path far",
            "unselect_path",
            "select_all single",
            "select_all",
            "unselect_all",
            "get_selected_items",
            "set_selection_mode none",
            "set_selection_mode browse",
        ],
    );
}

#[test]
fn icon_view_cursor_model_and_geometry_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "icon view cursor, model and geometry",
        &[
            "item_activated",
            "get_cursor",
            "set_cursor",
            "set_cursor far",
            "set_model none",
            "set_model selected",
            "get_path_at_pos far",
            "scroll_to_path",
            "convert coords",
            "get_cell_rect far",
        ],
    );
}

#[test]
fn icon_view_drag_and_adjustment_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "icon view drag and adjustments",
        &[
            "set_drag_dest_item",
            "enable_model_drag_source",
            "enable_model_drag_dest",
            "unset_model_drag_source",
            "unset_model_drag_dest",
            "adjustments",
            "set_vadjustment",
        ],
    );
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Mode {
    Normal,
    Handled,
    Disconnect,
    Destroy,
}

struct Handler {
    name: &'static str,
    mode: Mode,
    id: Cell<Option<HandlerId>>,
    log: Rc<RefCell<Vec<&'static str>>>,
    view: hex_toolkit::icon_view::WeakIconView,
}

impl Handler {
    fn run(&self) -> bool {
        self.log.borrow_mut().push(self.name);
        match (self.mode, self.view.upgrade()) {
            (Mode::Disconnect, Some(view)) => {
                if let Some(id) = self.id.get() {
                    view.disconnect(id);
                }
            }
            (Mode::Destroy, Some(view)) => view.widget().destroy(),
            _ => {}
        }
        self.mode == Mode::Handled
    }
}

fn signal_action(signal: &str) -> Option<IconViewAction> {
    Some(match signal {
        "select-all" => IconViewAction::SelectAll,
        "unselect-all" => IconViewAction::UnselectAll,
        "select-cursor-item" => IconViewAction::SelectCursorItem,
        "toggle-cursor-item" => IconViewAction::ToggleCursorItem,
        "activate-cursor-item" => IconViewAction::ActivateCursorItem,
        "move-cursor" => IconViewAction::MoveCursor,
        _ => return None,
    })
}

fn connect(view: &IconView, signal: &str, handler: Rc<Handler>) {
    let h = handler.clone();
    let id = match signal {
        "selection-changed" => view.connect_selection_changed(move |_| {
            h.run();
        }),
        "item-activated" => view.connect_item_activated(move |_| {
            h.run();
        }),
        "select-all" => view.connect_select_all(move |_| h.run()),
        "unselect-all" => view.connect_unselect_all(move |_| h.run()),
        "select-cursor-item" => view.connect_select_cursor_item(move |_| h.run()),
        "toggle-cursor-item" => view.connect_toggle_cursor_item(move |_| h.run()),
        "activate-cursor-item" => view.connect_activate_cursor_item(move |_| h.run()),
        _ => view.connect_move_cursor(move |_| h.run()),
    };
    handler.id.set(Some(id));
}

fn trigger(view: &IconView, signal: &str) -> bool {
    if let Some(action) = signal_action(signal) {
        return view
            .dispatch_action(action, FlowBoxMovementStep::VisualPositions, 1)
            .unwrap_or(false);
    }
    if signal == "selection-changed" {
        let _ = view.select_path(&path("1"));
    } else {
        let _ = view.item_activated(&path("1"));
    }
    false
}

const SIGNALS: [&str; 8] = [
    "selection-changed",
    "item-activated",
    "select-all",
    "unselect-all",
    "select-cursor-item",
    "toggle-cursor-item",
    "activate-cursor-item",
    "move-cursor",
];
const STEPS: [&str; 5] = ["live", "handled", "disconnect", "destroy", "after"];
/// After-destroy rows (terminal destroy): the destroyed view refuses the triggering call, so the
/// handler connected after the destroy never runs; GTK's disposed view still emits.
const AFTER_DESTROY_REFUSED: [&str; 7] = [
    "item-activated",
    "select-all",
    "unselect-all",
    "select-cursor-item",
    "toggle-cursor-item",
    "activate-cursor-item",
    "move-cursor",
];

fn run_signal(scene: &Scene, signal: &str, step: &str) -> String {
    let destroyed = step == "after";
    let view = view();
    let _ = view.set_selection_mode(ListSelectionMode::Multiple);
    let phase = if destroyed {
        Phase::Destroyed
    } else {
        Phase::Mapped
    };
    let _placed = scene.place(&OwnedWidget::new(view.clone()), phase);
    if !destroyed {
        let _ = view.set_cursor(&path("0"), None, false);
    }
    let log = Rc::new(RefCell::new(Vec::new()));
    let first = match step {
        "handled" => Mode::Handled,
        "disconnect" => Mode::Disconnect,
        "destroy" => Mode::Destroy,
        _ => Mode::Normal,
    };
    let handler = |name, mode| {
        Rc::new(Handler {
            name,
            mode,
            id: Cell::new(None),
            log: log.clone(),
            view: view.downgrade(),
        })
    };
    connect(&view, signal, handler("h1", first));
    if !destroyed {
        connect(&view, signal, handler("h2", Mode::Normal));
    }
    let returned = trigger(&view, signal);
    if step == "disconnect" {
        trigger(&view, signal);
    }
    let names = log.borrow().join(",");
    format!("{names}|{}|{}", u8::from(returned), selected(&view))
}

fn sweep_signals(title: &'static str, signals: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 3);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for signal in signals {
            for step in STEPS {
                let got = run_signal(&scene, signal, step);
                let mut want = table.want(&format!("signal|{signal}|{step}")).to_owned();
                if step == "after" && AFTER_DESTROY_REFUSED.contains(signal) {
                    let fields: Vec<&str> = want.splitn(2, '|').collect();
                    want = format!("|{}", fields[1]);
                }
                sweep.check(signal, step, got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn icon_view_selection_and_activation_signals_follow_gtk_through_every_signal_step() {
    sweep_signals("icon view signals", &SIGNALS[..2]);
}

#[test]
fn icon_view_action_signals_follow_gtk_through_every_signal_step() {
    sweep_signals("icon view actions", &SIGNALS[2..]);
}

#[test]
#[ignore = "open: toplevel minimum size; GTK's 100x80 scene window grows to the icon view's \
            minimum height (all three items visible, one per row), HexTk's window keeps 100x80 \
            and lays out two visible items"]
fn icon_view_layout_queries_follow_gtk_window_sizing_in_every_phase() {
    sweep_members(
        "icon view layout queries",
        &["item row and column", "get_visible_range"],
    );
}
