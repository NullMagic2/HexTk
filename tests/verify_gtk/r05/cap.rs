//! Module: hex_toolkit.tests.verify_gtk.r05.cap
//! Purpose: Sweep GtkCellAccessibleParent against GTK 3.24: every method on a tree view's cells in
//! an unrealized, mapped, hidden and expanded view and on stale, column-less, foreign and
//! destroyed cells; a logging class shows which virtual method each public call runs.
//! Created: 2026-11-28
//! Architecture: Rows come from probes/cap.out (V/probes/gtk2-r05/cap.c): mode|state|cell|member
//! |value|[vfuncs]. Tree store a{a0,a1} b c; column "Name" (editable text, expander) and "Flag"
//! (text + toggle: a container cell). Geometry is printed against the view's own cell area,
//! expander size and bin offset, so fonts and theme drop out.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{path, show_path};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::accessibility::{
    AccessibleCoordinates, CellAccessible, CellAccessibleError, CellAccessibleNode,
    CellAccessibleParent, CellAccessibleParentClass, CellRelationSet,
};
use hex_toolkit::cell_renderer::{
    CellRenderer, CellRendererFlags, CellRendererText, CellRendererToggle,
};
use hex_toolkit::column_store::{ColumnIter, ColumnTreeStore, ColumnType, ColumnValue};
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/cap.out");
const KEY_FIELDS: usize = 4;
const WIDTH: i32 = 300;
const HEIGHT: i32 = 200;
const SETTLE: Duration = Duration::from_millis(50);
const NAME: usize = 0;
const FLAG: usize = 1;
const EXTRA: usize = 2;
/// Invalid cells: GTK crashes, loops or reads freed data (rows "crash" or unstable values);
/// HexTk refuses every member without changes. The probe row must exist; not compared.
const INVALID_KINDS: [&str; 4] = ["stale", "nocolumn", "foreign", "destroyed"];
/// Unrealized view: GTK's area follows a failed realized assertion (zero rect plus expander) and
/// its extents read no bin window; HexTk refuses both.
const UNREALIZED_GEOMETRY: &str = "unrealized:";
/// Question: HexTk's parent takes renderer cells only, so the container answers through its first
/// renderer's slot; GTK's container area is the whole column cell ("x+0,y+0,w,h").
const CONTAINER_AREA: (&str, &str) = ("|b.flag|get_cell_area", "x+0,y+0,rw,h");
/// GTK's edit grabs the cell focus, then its misspelt real-select-cursor-row emission fails, so
/// no editing starts (HexTk follows since fin-gtk).
const EDIT: &str = "edit";

type Log = Rc<RefCell<Vec<&'static str>>>;

struct Base;
impl CellAccessibleParentClass for Base {}

/// Logs each virtual method, then chains to the default class.
struct Logger(Log);

impl Logger {
    fn note(&self, name: &'static str) {
        self.0.borrow_mut().push(name);
    }
}

type R<T> = Result<T, CellAccessibleError>;

impl CellAccessibleParentClass for Logger {
    fn activate(&self, p: &CellAccessibleParent, c: &CellAccessible) -> R<bool> {
        self.note("activate");
        Base.activate(p, c)
    }
    fn edit(&self, p: &CellAccessibleParent, c: &CellAccessible) -> R<bool> {
        self.note("edit");
        Base.edit(p, c)
    }
    fn expand_collapse(&self, p: &CellAccessibleParent, c: &CellAccessible) -> R<bool> {
        self.note("expand_collapse");
        Base.expand_collapse(p, c)
    }
    fn get_cell_area(&self, p: &CellAccessibleParent, c: &CellAccessible) -> R<GdkRectangle> {
        self.note("get_cell_area");
        Base.get_cell_area(p, c)
    }
    fn get_cell_extents(
        &self,
        p: &CellAccessibleParent,
        c: &CellAccessible,
        coordinates: AccessibleCoordinates,
    ) -> R<GdkRectangle> {
        self.note("get_cell_extents");
        Base.get_cell_extents(p, c, coordinates)
    }
    fn get_cell_position(&self, p: &CellAccessibleParent, c: &CellAccessible) -> R<(usize, usize)> {
        self.note("get_cell_position");
        Base.get_cell_position(p, c)
    }
    fn get_child_index(&self, p: &CellAccessibleParent, c: &CellAccessible) -> R<usize> {
        self.note("get_child_index");
        Base.get_child_index(p, c)
    }
    fn get_column_header_cells(
        &self,
        p: &CellAccessibleParent,
        c: &CellAccessible,
    ) -> R<Vec<OwnedWidget>> {
        self.note("get_column_header_cells");
        Base.get_column_header_cells(p, c)
    }
    fn get_renderer_state(
        &self,
        p: &CellAccessibleParent,
        c: &CellAccessible,
    ) -> R<CellRendererFlags> {
        self.note("get_renderer_state");
        Base.get_renderer_state(p, c)
    }
    fn get_row_header_cells(
        &self,
        p: &CellAccessibleParent,
        c: &CellAccessible,
    ) -> R<Vec<OwnedWidget>> {
        self.note("get_row_header_cells");
        Base.get_row_header_cells(p, c)
    }
    fn grab_focus(&self, p: &CellAccessibleParent, c: &CellAccessible) -> R<bool> {
        self.note("grab_focus");
        Base.grab_focus(p, c)
    }
    fn update_relationset(
        &self,
        p: &CellAccessibleParent,
        c: &CellAccessible,
        relations: &mut CellRelationSet,
    ) -> R<()> {
        self.note("update_relationset");
        Base.update_relationset(p, c, relations)
    }
}

/// The probe's scene: store, view, the two columns, their renderers, the accessible parent.
struct Built {
    store: ColumnTreeStore,
    view: TreeView,
    name: TreeViewColumn,
    flag: TreeViewColumn,
    text: CellRenderer,
    parent: CellAccessibleParent,
    log: Log,
    signals: Rc<RefCell<Vec<String>>>,
    window: Option<Window>,
}

impl Drop for Built {
    fn drop(&mut self) {
        if let Some(window) = self.window.take() {
            window.widget().destroy();
        }
    }
}

fn string(value: &str) -> ColumnValue {
    ColumnValue::String(Some(value.to_owned()))
}

fn build(logging: bool) -> Built {
    let store =
        ColumnTreeStore::new(&[ColumnType::String, ColumnType::Bool, ColumnType::String]).unwrap();
    let row = |parent: Option<&ColumnIter>, name: &str, flag: bool| {
        let extra = format!("x{name}");
        store
            .insert_with_values(
                parent,
                -1,
                &[
                    (NAME, string(name)),
                    (FLAG, ColumnValue::Bool(flag)),
                    (EXTRA, string(&extra)),
                ],
            )
            .unwrap()
    };
    let a = row(None, "a", true);
    row(Some(&a), "a0", false);
    row(Some(&a), "a1", true);
    row(None, "b", false);
    row(None, "c", true);
    let view = TreeView::new_with_model(store.model()).unwrap();
    let text = CellRendererText::new();
    text.set_editable(true).unwrap();
    let text = text.renderer();
    let name = TreeViewColumn::new_with_attributes("Name", &text, &[("text", NAME)]).unwrap();
    // GTK's gtk_tree_view_column_new_with_attributes packs with expand TRUE, as HexTk does.
    view.append_column(&name).unwrap();
    let flag = TreeViewColumn::new().unwrap();
    flag.set_title("Flag").unwrap();
    let extra = CellRendererText::new().renderer();
    let toggle = CellRendererToggle::new().renderer();
    flag.pack_start(&extra, false).unwrap();
    flag.pack_start(&toggle, false).unwrap();
    flag.add_attribute(&extra, "text", EXTRA).unwrap();
    flag.add_attribute(&toggle, "active", FLAG).unwrap();
    view.append_column(&flag).unwrap();
    let signals: Rc<RefCell<Vec<String>>> = Rc::default();
    let sink = signals.clone();
    view.connect_row_activated(move |event| {
        let title = event
            .column
            .as_ref()
            .map_or("none".to_owned(), |c| c.get_title());
        sink.borrow_mut().push(format!(
            "row-activated:{}:{title}",
            show_path(Some(&event.path))
        ));
    });
    let sink = signals.clone();
    text.connect_editing_started(move |event| {
        sink.borrow_mut()
            .push(format!("editing-started:{}", event.path));
    });
    let log: Log = Rc::default();
    let parent = if logging {
        CellAccessibleParent::with_class(&view, Rc::new(Logger(log.clone()))).unwrap()
    } else {
        CellAccessibleParent::for_tree_view(&view).unwrap()
    };
    Built {
        store,
        view,
        name,
        flag,
        text,
        parent,
        log,
        signals,
        window: None,
    }
}

fn place(scene: &Scene, built: &mut Built) {
    let window = scene.window();
    window.set_default_size(WIDTH, HEIGHT).unwrap();
    let widget = built.view.widget();
    window
        .set_child(Some(&OwnedWidget::new(built.view.clone())))
        .unwrap();
    widget.show().unwrap();
    window.widget().show().unwrap();
    assert!(scene.settle_until(|| widget.get_mapped()), "the view maps");
    scene.settle_for(SETTLE);
    built.window = Some(window);
}

/// A cell under test: a renderer cell, a container cell, or a container's renderer child.
enum Cell {
    Renderer(CellAccessible),
    Container(hex_toolkit::accessibility::ContainerCellAccessible),
}

impl Cell {
    /// The renderer cell the parent methods take; a container answers through its first child
    /// row info, as GTK's top cell lookup does.
    fn target(&self) -> CellAccessible {
        match self {
            Cell::Renderer(cell) => cell.clone(),
            Cell::Container(container) => match &container.get_children()[0] {
                CellAccessibleNode::Cell(cell) => cell.clone(),
                CellAccessibleNode::Container(_) => panic!("nested container"),
            },
        }
    }
}

fn renderer_cell(built: &Built, row: &str, column: &TreeViewColumn) -> Cell {
    let renderer = column.layout().get_cells()[0].clone();
    Cell::Renderer(
        built
            .parent
            .cell(&path(row), column, Some(&renderer))
            .unwrap(),
    )
}

/// Where a cell's geometry comes from: its row, column and renderer index in the column.
struct Geometry<'a> {
    path: &'a str,
    column: &'a TreeViewColumn,
    renderer: Option<usize>,
}

fn expander_size(view: &TreeView) -> i32 {
    match view.widget().style_get_property("expander-size") {
        Ok(hex_toolkit::style_values::StyleValue::Number(value)) => value as i32,
        other => panic!("expander-size: {other:?}"),
    }
}

fn symbol(value: i32, names: &[(&str, i32)]) -> String {
    names
        .iter()
        .find(|(_, candidate)| *candidate == value)
        .map_or_else(|| value.to_string(), |(name, _)| (*name).to_owned())
}

/// The probe's area_sym: the accessible area against the view's cell area of the row and column.
fn area_symbol(view: &TreeView, geometry: &Geometry, area: GdkRectangle) -> String {
    let base = view
        .get_cell_area(Some(&path(geometry.path)), Some(geometry.column))
        .unwrap();
    let e = expander_size(view);
    let (pos, rw) = geometry.renderer.map_or((-1000, -1000), |index| {
        let renderer = geometry.column.layout().get_cells()[index].clone();
        let (x, width) = geometry
            .column
            .cell_get_position(&renderer)
            .unwrap()
            .unwrap();
        (x, width as i32)
    });
    let dx = symbol(
        area.x - base.x,
        &[
            ("0", 0),
            ("pos", pos),
            ("E+4", e + 4),
            ("E+4+pos", e + 4 + pos),
        ],
    );
    let width = symbol(
        area.width,
        &[
            ("w", base.width),
            ("w-(E+4)", base.width - e - 4),
            ("rw", rw),
        ],
    );
    let height = if area.height == base.height {
        "h".to_owned()
    } else {
        area.height.to_string()
    };
    format!("x+{dx},y+{},{width},{height}", area.y - base.y)
}

/// The probe's extents_sym: the widget-coordinate extents against the area and bin offset.
fn extents_symbol(view: &TreeView, area: GdkRectangle, extents: GdkRectangle) -> String {
    let (bx, by) = view.convert_bin_window_to_widget_coords(0, 0).unwrap();
    let axis = |value: i32, base: i32, offset: i64| {
        if value == i32::MIN {
            "min".to_owned()
        } else if i64::from(value) == i64::from(base) + offset {
            "area+bin".to_owned()
        } else {
            (value - base).to_string()
        }
    };
    let size = |value: i32, base: i32, name: &str| {
        if value == base {
            name.to_owned()
        } else {
            value.to_string()
        }
    };
    format!(
        "{},{},{},{}",
        axis(extents.x, area.x, bx),
        axis(extents.y, area.y, by),
        size(extents.width, area.width, "w"),
        size(extents.height, area.height, "h")
    )
}

fn headers(value: R<Vec<OwnedWidget>>) -> String {
    match value {
        Ok(cells) if cells.is_empty() => "null".to_owned(),
        Ok(cells) => cells.len().to_string(),
        Err(_) => "refused".to_owned(),
    }
}

fn relations(set: &CellRelationSet) -> String {
    let mut parts = Vec::new();
    if !set.node_child_of.is_empty() {
        parts.push(format!("node-child-of:{}", set.node_child_of.len()));
    }
    if !set.node_parent_of.is_empty() {
        parts.push(format!("node-parent-of:{}", set.node_parent_of.len()));
    }
    if parts.is_empty() {
        "none".to_owned()
    } else {
        parts.join(";")
    }
}

fn shown<T>(value: R<T>, show: impl FnOnce(T) -> String) -> String {
    value.map_or_else(|_| "refused".to_owned(), show)
}

fn cursor(view: &TreeView) -> String {
    let (path, column) = view.get_cursor().unwrap_or((None, None));
    let path = path.map_or("none".to_owned(), |path| show_path(Some(&path)));
    let column = column.map_or("none".to_owned(), |column| column.get_title());
    format!("{path}/{column}:{}", u8::from(view.widget().is_focus()))
}

fn expanded(view: &TreeView) -> u8 {
    u8::from(view.row_expanded(&path("0")).unwrap_or(false))
}

struct Rows<'a> {
    built: &'a Built,
    mode: &'static str,
    out: Vec<(String, String)>,
}

impl Rows<'_> {
    fn row(&mut self, state: &str, cell: &str, member: &str, value: String) {
        let calls = std::mem::take(&mut *self.built.log.borrow_mut()).join(",");
        self.out.push((
            format!("{}|{state}|{cell}|{member}", self.mode),
            format!("{value}|[{calls}]"),
        ));
    }

    fn signals(&self) -> String {
        format!(
            "{{{}}}",
            std::mem::take(&mut *self.built.signals.borrow_mut()).join(",")
        )
    }

    /// The probe's members(): reads, then (mutate) grab_focus, activate, expand_collapse, edit.
    fn members(&mut self, state: &str, name: &str, cell: &Cell, geometry: &Geometry, mutate: bool) {
        let parent = self.built.parent.clone();
        let target = cell.target();
        self.built.log.borrow_mut().clear();
        let value = shown(parent.get_cell_position(&target), |(r, c)| {
            format!("{r},{c}")
        });
        self.row(state, name, "get_cell_position", value);
        let value = shown(parent.get_child_index(&target), |index| index.to_string());
        self.row(state, name, "get_child_index", value);
        let view = &self.built.view;
        let area = parent.get_cell_area(&target);
        let value = match &area {
            Ok(area) => area_symbol(view, geometry, *area),
            Err(_) => "refused".to_owned(),
        };
        self.row(state, name, "get_cell_area", value);
        let extents = parent.get_cell_extents(&target, AccessibleCoordinates::Widget);
        let value = match (&area, extents) {
            (Ok(area), Ok(extents)) => extents_symbol(view, *area, extents),
            _ => "refused".to_owned(),
        };
        self.row(state, name, "get_cell_extents", value);
        let value = shown(parent.get_renderer_state(&target), |flags| {
            format!("{:#x}", flags.bits())
        });
        self.row(state, name, "get_renderer_state", value);
        let value = headers(parent.get_column_header_cells(&target));
        self.row(state, name, "get_column_header_cells", value);
        let value = headers(parent.get_row_header_cells(&target));
        self.row(state, name, "get_row_header_cells", value);
        let mut set = CellRelationSet::default();
        let value = shown(parent.update_relationset(&target, &mut set), |()| {
            relations(&set)
        });
        self.row(state, name, "update_relationset", value);
        if !mutate {
            return;
        }
        let view = &self.built.view;
        let alive = !view.widget().is_destroyed();
        self.built.signals.borrow_mut().clear();
        let before = cursor(view);
        let ok = parent.grab_focus(&target);
        let value = match ok {
            Ok(ok) => format!("{} {before} {}", u8::from(ok), cursor(view)),
            Err(_) => format!("refused {before} {}", cursor(view)),
        };
        self.row(state, name, "grab_focus", value);
        let refused = parent.activate(&target).is_err();
        let value = format!("{}{}", if refused { "refused" } else { "" }, self.signals());
        self.row(state, name, "activate", value);
        let e0 = expanded(view);
        let refused = parent.expand_collapse(&target).is_err();
        let e1 = expanded(view);
        let mark = if refused { "refused " } else { "" };
        self.row(state, name, "expand_collapse", format!("{mark}{e0}>{e1}"));
        if alive && e1 != e0 {
            let _ = parent.expand_collapse(&target);
        }
        self.built.log.borrow_mut().clear();
        let refused = parent.edit(&target).is_err();
        let value = format!("{}{}", if refused { "refused" } else { "" }, self.signals());
        self.row(state, name, EDIT, value);
        if alive {
            let _ = view.set_cursor(&path("0"), None, false);
        }
        self.built.log.borrow_mut().clear();
        self.built.signals.borrow_mut().clear();
    }
}

/// One live phase of the probe's run(): cells made first, then the view hidden.
fn live_rows(scene: &Scene, logging: bool, state: &str) -> Vec<(String, String)> {
    let mut built = build(logging);
    if state != "unrealized" {
        place(scene, &mut built);
    }
    let a0 = renderer_cell(&built, "0", &built.name);
    let b1 = Cell::Container(
        built
            .parent
            .container_cell(&path("1"), &built.flag)
            .unwrap(),
    );
    let c0 = renderer_cell(&built, "2", &built.name);
    let toggle = match &b1 {
        Cell::Container(container) => match &container.get_children()[1] {
            CellAccessibleNode::Cell(cell) => Cell::Renderer(cell.clone()),
            CellAccessibleNode::Container(_) => panic!("nested container"),
        },
        Cell::Renderer(_) => unreachable!(),
    };
    if state == "hidden" {
        built.view.widget().hide().unwrap();
    }
    let mode = if logging { "logging" } else { "plain" };
    let mut rows = Rows {
        built: &built,
        mode,
        out: Vec::new(),
    };
    let at = |path, column, renderer| Geometry {
        path,
        column,
        renderer,
    };
    let (name, flag) = (&built.name, &built.flag);
    rows.members(state, "a.name", &a0, &at("0", name, None), false);
    rows.members(state, "b.flag", &b1, &at("1", flag, Some(0)), false);
    rows.members(
        state,
        "b.flag.toggle",
        &toggle,
        &at("1", flag, Some(1)),
        false,
    );
    rows.members(state, "c.name", &c0, &at("2", name, None), true);
    rows.members(state, "a.name", &a0, &at("0", name, None), true);
    if state == "mapped" {
        built.view.expand_row(&path("0"), false).unwrap();
        let ax = renderer_cell(&built, "0", &built.name);
        let a00 = renderer_cell(&built, "0:0", &built.name);
        rows.members("expanded", "a.name", &ax, &at("0", name, None), false);
        rows.members("expanded", "a0.name", &a00, &at("0:0", name, None), false);
        built.view.get_selection().select_path(&path("1")).unwrap();
        built.name.set_sort_indicator(true);
        built.log.borrow_mut().clear();
        let value = shown(built.parent.get_renderer_state(&a00.target()), |flags| {
            format!("{:#x}", flags.bits())
        });
        rows.row("expanded", "a0.name", "get_renderer_state selected", value);
    }
    rows.out
}

/// Builds an invalid cell of the probe's kind on a mapped view.
fn invalid_rows(scene: &Scene, logging: bool, kind: &str) -> Vec<(String, String)> {
    let mut built = build(logging);
    place(scene, &mut built);
    let mut other = build(false);
    let (cell, name) = match kind {
        "stale" => {
            let cell = renderer_cell(&built, "2", &built.name);
            let mut iter = ColumnIter::invalid();
            assert!(built.store.model().get_iter(&mut iter, &path("2")).unwrap());
            built.store.remove(&mut iter).unwrap();
            (cell, "c.name")
        }
        "nocolumn" => {
            let cell = Cell::Container(
                built
                    .parent
                    .container_cell(&path("1"), &built.flag)
                    .unwrap(),
            );
            built.view.remove_column(&built.flag).unwrap();
            (cell, "b.flag")
        }
        "foreign" => {
            place(scene, &mut other);
            let renderer = other.text.clone();
            let cell = other
                .parent
                .cell(&path("1"), &other.name, Some(&renderer))
                .unwrap();
            (Cell::Renderer(cell), "b.name")
        }
        _ => {
            let cell = renderer_cell(&built, "2", &built.name);
            built.view.widget().destroy();
            (cell, "c.name")
        }
    };
    let mode = if logging { "logging" } else { "plain" };
    let mut rows = Rows {
        built: &built,
        mode,
        out: Vec::new(),
    };
    let geometry = Geometry {
        path: "0",
        column: &built.name,
        renderer: None,
    };
    rows.members(kind, name, &cell, &geometry, true);
    rows.out
}

fn invalid_row_matches(member: &str, got: &str, logging: bool) -> bool {
    let value = got.split('|').next().unwrap();
    let calls = if logging {
        format!("[{member}]")
    } else {
        "[]".to_owned()
    };
    let refused = match member {
        "grab_focus" => {
            value.starts_with("refused ") && {
                let parts: Vec<&str> = value.split(' ').collect();
                parts.len() == 3 && parts[1] == parts[2]
            }
        }
        "activate" | EDIT => value == "refused{}",
        "expand_collapse" => {
            value.starts_with("refused ") && {
                let (before, after) = value["refused ".len()..].split_once('>').unwrap();
                before == after
            }
        }
        _ => value == "refused",
    };
    refused && got.ends_with(&calls)
}

fn live_sweep(logging: bool, with_edit: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mode = if logging { "logging" } else { "plain" };
        let mut sweep = Sweep::new(&format!("cell accessible parent ({mode})"));
        for state in ["unrealized", "mapped", "hidden"] {
            let got = live_rows(&scene, logging, state);
            let mut seen: Vec<String> = Vec::new();
            for (key, value) in &got {
                if key.ends_with(&format!("|{EDIT}")) != with_edit {
                    continue;
                }
                let occurrence = seen.iter().filter(|k| *k == key).count();
                seen.push(key.clone());
                let want = table.values(key);
                let want = want.get(occurrence).copied().unwrap_or("<missing>");
                let named;
                let container;
                let want =
                    if key.ends_with(CONTAINER_AREA.0) && !want.starts_with(UNREALIZED_GEOMETRY) {
                        let calls = want.rsplit('|').next().unwrap();
                        container = format!("{}|{calls}", CONTAINER_AREA.1);
                        container.as_str()
                    } else {
                        want
                    };
                let want = if want.starts_with(UNREALIZED_GEOMETRY) {
                    let calls = want.rsplit('|').next().unwrap();
                    named = format!("refused|{calls}");
                    named.as_str()
                } else {
                    want
                };
                sweep.check(key, state, value.as_str(), want);
            }
        }
        sweep.finish();
    });
}

fn invalid_sweep(logging: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mode = if logging { "logging" } else { "plain" };
        let mut sweep = Sweep::new(&format!("invalid cells ({mode})"));
        // The live mapped rows first, so each member is seen live and then refused.
        for (key, got) in live_rows(&scene, logging, "mapped") {
            let named = key.ends_with(CONTAINER_AREA.0);
            if key.ends_with(&format!("|{EDIT}")) || !key.contains("|mapped|") || named {
                continue;
            }
            let want = table.values(&key);
            sweep.check(
                &key,
                "mapped",
                got.as_str(),
                want.first().copied().unwrap_or("?"),
            );
        }
        for kind in INVALID_KINDS {
            for (key, got) in invalid_rows(&scene, logging, kind) {
                let member = key.rsplit('|').next().unwrap().to_owned();
                let _probe_row = table.want(&key);
                let matches = invalid_row_matches(&member, &got, logging);
                let shown = if matches {
                    "refused, unchanged"
                } else {
                    got.as_str()
                };
                sweep.check(&key, kind, shown, "refused, unchanged");
            }
        }
        sweep.finish();
    });
}

#[test]
fn cell_accessible_parent_methods_answer_like_gtk_in_every_view_state() {
    live_sweep(false, false);
}

#[test]
fn cell_accessible_parent_virtual_methods_run_once_per_public_call_like_gtk() {
    live_sweep(true, false);
}

#[test]
fn cell_accessible_parent_refuses_stale_foreign_and_destroyed_cells_without_changes() {
    invalid_sweep(false);
}

#[test]
fn cell_accessible_parent_class_still_runs_for_invalid_cells_like_gtk() {
    invalid_sweep(true);
}

#[test]
fn cell_accessible_parent_edit_starts_no_editing_like_gtk() {
    live_sweep(false, true);
}
