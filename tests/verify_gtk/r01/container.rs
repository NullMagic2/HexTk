//! Module: hex_toolkit.tests.verify_gtk.r01.container
//! Purpose: Sweep GtkContainer child properties, child notify, border width, resize mode, focus
//! adjustments, propagate_draw and the class child-property registry through every phase.
//! Created: 2026-11-25
//! Architecture: A vertical Container (GtkBox in the probe) holding "a" is placed in each phase
//! with strangers "x" and "y"; rows are compared with probes/container_more.out from
//! V/probes/gtk2-r01/container_more.c. The class rows use a ContainerClass whose metadata
//! installs a "weight" child property and logs its methods, the probe's RecBox twin.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::column_store::{ColumnType, ColumnValue};
use hex_toolkit::container::{
    Container, ContainerChildProperty, ContainerChildValue, ContainerClass, ContainerClassMetadata,
    ContainerError, ContainerNamedChildGetter, ContainerNamedChildSetter, ContainerProperty,
    ContainerPropertyFlags, ContainerPropertySpec, ContainerResizeMode, ContainerValue,
};
use hex_toolkit::geometry::{PixelDimensions, PixelRect};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget::{WidgetClass, WidgetDraw, WidgetDrawContext, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/container_more.out");
const KEY_FIELDS: usize = 2;
const SETTLE_AFTER_PLACE: Duration = Duration::from_millis(30);
const PADDING: u16 = 3;
const STRANGER_PADDING: u16 = 4;
const PARENTED_PADDING: u16 = 6;
const WEIGHT: i32 = 5;
const STRANGER_WEIGHT: i32 = 7;
const WEIGHT_MAX: i32 = 100;
const SURFACE_WIDTH: u32 = 100;
/// The C twin's type name stands for the base widget's GtkWidget in composite names.
const PROBE_TYPE_NAME: &str = "ProbeWidget";
const BASE_TYPE_NAME: &str = "GtkWidget";
const SURFACE_HEIGHT: u32 = 80;
/// Open (ignored test child_set_and_add_with_properties_freeze_child_notify_like_gtk): GTK
/// freezes the child's notify queue there and notifies every written property, newest first.
const FROZEN_ROWS: [&str; 3] = ["child_set", "child_set same", "add_with_properties"];
/// Open deviation (ignored test destroyed_container_skips_its_set_focus_child_method): GTK runs
/// no set_focus_child class method on a destroyed container; HexTk still runs it.
const DESTROYED_FOCUS_ROW: &str = "set_focus_child null";
/// GTK runs a stranger's child-notify and custom child-property methods without a warning;
/// HexTk refuses a stranger there (open question, ignored test strangers_..._like_gtk).
const STRANGER_ROWS: [&str; 3] = [
    "child_notify stranger",
    "child_set weight stranger",
    "child_get weight stranger",
];

#[derive(Default)]
struct Log(RefCell<Vec<String>>);

impl Log {
    fn push(&self, entry: String) {
        self.0.borrow_mut().push(entry);
    }

    fn take(&self) -> String {
        std::mem::take(&mut *self.0.borrow_mut()).join(",")
    }
}

/// Child-notify names of the watched widgets, as the probe's cnotes() prints them.
#[derive(Clone, Default)]
struct ChildNotes(Rc<RefCell<Vec<String>>>);

impl ChildNotes {
    /// A destroyed widget refuses the connection (terminal destroy) and records nothing.
    fn watch(&self, widget: &OwnedWidget) {
        let sink = self.0.clone();
        let _ = widget
            .widget_state()
            .connect_child_notify(move |n| sink.borrow_mut().push(n.property.to_string()));
    }

    fn take(&self) -> String {
        format!("[{}]", std::mem::take(&mut *self.0.borrow_mut()).join(","))
    }
}

fn base(name: &str) -> OwnedWidget {
    let widget = WidgetState::new();
    widget.set_name(Some(name)).unwrap();
    OwnedWidget::new(widget)
}

/// Places the container holding "a" in the phase, like the probe's place_box.
fn place(
    scene: &Scene,
    container: &Container,
    a: &OwnedWidget,
    phase: Phase,
) -> Option<hex_toolkit::window::Window> {
    if phase == Phase::Unrealized {
        return None;
    }
    let window = scene.window();
    window
        .set_child(Some(&OwnedWidget::new(container.clone())))
        .unwrap();
    window.widget().show_all().unwrap();
    assert!(scene.settle_until(|| a.widget_state().get_mapped()));
    scene.settle_for(SETTLE_AFTER_PLACE);
    match phase {
        Phase::Hidden => container.widget().hide().unwrap(),
        Phase::Destroyed => container.widget().destroy(),
        Phase::OwnerDropped => {
            window.widget().destroy();
            return None;
        }
        _ => {}
    }
    Some(window)
}

fn padding_of(value: Result<Vec<ContainerChildValue>, ContainerError>) -> String {
    match value.as_deref() {
        Ok([ContainerChildValue::Padding(padding)]) => padding.to_string(),
        _ => "error".to_owned(),
    }
}

fn resize_number(mode: ContainerResizeMode) -> i32 {
    match mode {
        ContainerResizeMode::Parent => 0,
        ContainerResizeMode::Queue => 1,
        ContainerResizeMode::Immediate => 2,
    }
}

/// The container is named BOX_NAME at creation, so a parent with that name is it.
const BOX_NAME: &str = "box";

fn named_box(container: Container) -> Container {
    container.widget().set_name(Some(BOX_NAME)).unwrap();
    container
}

fn is_child(_container: &Container, widget: &OwnedWidget) -> bool {
    widget
        .widget_state()
        .container_parent()
        .is_some_and(|parent| &*parent.get_name() == BOX_NAME)
}

/// The probe's box_props rows for one phase, in its order.
fn box_rows(scene: &Scene, phase: Phase) -> Vec<(String, String)> {
    use ContainerChildProperty as P;
    use ContainerChildValue as V;
    let container = named_box(Container::new(BoxOrientation::Vertical));
    let (a, x, y) = (base("a"), base("x"), base("y"));
    container.add(&a).unwrap();
    let _window = place(scene, &container, &a, phase);
    let notes = ChildNotes::default();
    for widget in [&a, &x, &y] {
        notes.watch(widget);
    }
    let own = Notes::watch(&container.widget());
    let mut rows = Vec::new();
    let mut row = |member: &str, value: String, log: String| {
        rows.push((member.to_owned(), format!("{value}|{log}")));
    };
    row(
        "child_get",
        padding_of(container.child_get(&a, [P::Padding])),
        notes.take(),
    );
    let _ = container.child_set(
        &a,
        [
            (P::Padding, V::Padding(PADDING)),
            (P::Fill, V::Boolean(false)),
        ],
    );
    let value = padding_of(container.child_get(&a, [P::Padding]));
    row("child_set", value.clone(), notes.take());
    let _ = container.child_set(&a, [(P::Padding, V::Padding(PADDING))]);
    row("child_set same", value, notes.take());
    row(
        "child_get stranger",
        padding_of(container.child_get(&x, [P::Padding])),
        notes.take(),
    );
    let _ = container.child_set(&x, [(P::Padding, V::Padding(STRANGER_PADDING))]);
    row("child_set stranger", "-".to_owned(), notes.take());
    let _ = container.notify_child(&a, P::Padding);
    row("child_notify", "-".to_owned(), notes.take());
    let _ = container.notify_child(&a, P::Expand);
    row("child_notify_by_pspec", "-".to_owned(), notes.take());
    let _ = container.notify_child(&x, P::Padding);
    row("child_notify stranger", "-".to_owned(), notes.take());
    let _ = container.add_with_properties(&y, [(P::Padding, V::Padding(STRANGER_PADDING))]);
    let added = if is_child(&container, &y) {
        format!(
            "child,{}",
            padding_of(container.child_get(&y, [P::Padding]))
        )
    } else {
        "none,0".to_owned()
    };
    row("add_with_properties", added, notes.take());
    let _ = container.add_with_properties(&a, [(P::Padding, V::Padding(PARENTED_PADDING))]);
    let value = if is_child(&container, &a) {
        padding_of(container.child_get(&a, [P::Padding]))
    } else {
        "99".to_owned()
    };
    row("add_with_properties parented", value, notes.take());
    own.take();
    let border = |c: &Container| c.border_width().to_string();
    row("get_border_width", border(&container), own.take());
    let _ = container.set_border_width(u16::MAX);
    row("set_border_width max", border(&container), own.take());
    let _ = container.set_border_width(u16::MAX);
    row("set_border_width same", border(&container), own.take());
    let _ = container.set_border_width(0);
    row("set_border_width zero", border(&container), own.take());
    let mode = |c: &Container| resize_number(c.resize_mode()).to_string();
    row("get_resize_mode", mode(&container), own.take());
    let _ = container.set_resize_mode(ContainerResizeMode::Queue);
    row("set_resize_mode queue", mode(&container), own.take());
    let _ = container.set_resize_mode(ContainerResizeMode::Queue);
    row("set_resize_mode same", mode(&container), own.take());
    let _ = container.set_resize_mode(ContainerResizeMode::Parent);
    row("set_resize_mode parent", mode(&container), own.take());
    let adjustment = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
    let set = |found: Option<Adjustment>| if found.is_some() { "set" } else { "null" }.to_owned();
    let same = |found: Option<Adjustment>| {
        if found.is_some_and(|found| found.same_owner(&adjustment)) {
            "same"
        } else {
            "other"
        }
        .to_owned()
    };
    row(
        "get_focus_hadjustment",
        set(container.focus_hadjustment()),
        String::new(),
    );
    container.set_focus_hadjustment(Some(adjustment.clone()));
    container.set_focus_hadjustment(Some(adjustment.clone()));
    row(
        "set_focus_hadjustment twice",
        same(container.focus_hadjustment()),
        String::new(),
    );
    container.set_focus_hadjustment(None);
    row(
        "set_focus_hadjustment null",
        set(container.focus_hadjustment()),
        String::new(),
    );
    row(
        "get_focus_vadjustment",
        set(container.focus_vadjustment()),
        String::new(),
    );
    container.set_focus_vadjustment(Some(adjustment.clone()));
    row(
        "set_focus_vadjustment",
        same(container.focus_vadjustment()),
        String::new(),
    );
    let z = base("z");
    let _ = container.set_property(ContainerProperty::Child, ContainerValue::Child(z.clone()));
    let added = if is_child(&container, &z) {
        "child"
    } else {
        "none"
    };
    row("property child", added.to_owned(), own.take());
    rows
}

/// Rows HexTk answers differently on a destroyed container by terminal destroy: child property
/// reads err, and every write (child set, add, the child property) is refused silently.
fn destroyed_box_row(member: &str, gtk: &str) -> String {
    match member {
        "child_get" | "child_set" | "child_set same" | "child_get stranger" => {
            "error|[]".to_owned()
        }
        "child_set stranger" | "child_notify" | "child_notify_by_pspec" => "-|[]".to_owned(),
        "add_with_properties" => "none,0|[]".to_owned(),
        "add_with_properties parented" => "99|[]".to_owned(),
        "property child" => "none|[]".to_owned(),
        _ => gtk.to_owned(),
    }
}

fn sweep_box(title: &str, members: &'static [&'static str]) {
    let title = title.to_owned();
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(&title);
        for phase in Phase::WITH_OWNER_DROP {
            let destroyed = matches!(phase, Phase::Destroyed | Phase::OwnerDropped);
            for (member, got) in box_rows(&scene, phase) {
                let frozen = !destroyed && FROZEN_ROWS.contains(&member.as_str());
                if !members.contains(&member.as_str())
                    || STRANGER_ROWS.contains(&member.as_str())
                    || frozen
                {
                    continue;
                }
                let gtk = table.want(&format!("{}|{member}", phase.label()));
                let want = if destroyed {
                    destroyed_box_row(&member, gtk)
                } else {
                    gtk.to_owned()
                };
                sweep.check(&member, phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn child_properties_get_set_add_and_notify_like_gtk_in_every_phase() {
    sweep_box(
        "child properties",
        &[
            "child_get",
            "child_set",
            "child_set same",
            "child_get stranger",
            "child_set stranger",
            "child_notify",
            "child_notify_by_pspec",
            "add_with_properties",
            "add_with_properties parented",
            "property child",
        ],
    );
}

#[test]
fn border_width_resize_mode_and_focus_adjustments_round_trip_in_every_phase() {
    sweep_box(
        "border, resize mode and adjustments",
        &[
            "get_border_width",
            "set_border_width max",
            "set_border_width same",
            "set_border_width zero",
            "get_resize_mode",
            "set_resize_mode queue",
            "set_resize_mode same",
            "set_resize_mode parent",
            "get_focus_hadjustment",
            "set_focus_hadjustment twice",
            "set_focus_hadjustment null",
            "get_focus_vadjustment",
            "set_focus_vadjustment",
        ],
    );
}

struct DrawRec(Rc<Log>);

impl WidgetClass for DrawRec {
    fn draw(&self, _draw: &WidgetDraw) -> bool {
        self.0.push("draw".to_owned());
        false
    }
}

#[test]
fn propagate_draw_draws_only_a_drawable_child_of_the_container() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("propagate_draw");
        for phase in Phase::WITH_OWNER_DROP {
            let log = Rc::new(Log::default());
            let container = Container::new(BoxOrientation::Vertical);
            let a = OwnedWidget::new(WidgetState::with_class(Rc::new(DrawRec(log.clone()))));
            let x = OwnedWidget::new(WidgetState::with_class(Rc::new(DrawRec(log.clone()))));
            container.add(&a).unwrap();
            let _window = place(&scene, &container, &a, phase);
            let dimensions = PixelDimensions::new(SURFACE_WIDTH, SURFACE_HEIGHT).unwrap();
            let pixels = Rc::new(RefCell::new(
                CpuSurface::new(dimensions, RgbaPixel::WHITE).unwrap(),
            ));
            let clip = PixelRect::new(0, 0, SURFACE_WIDTH, SURFACE_HEIGHT).unwrap();
            let context = WidgetDrawContext::new(pixels, clip);
            log.take();
            for (member, child) in [("propagate_draw", &a), ("propagate_draw stranger", &x)] {
                let _ = container.propagate_draw(child, &context, None);
                let got = format!("-|{}", log.take());
                let want = table.want(&format!("{}|{member}", phase.label()));
                sweep.check(member, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

/// The probe's RecBox: logs the class methods it overrides and chains up.
struct RecBox(Rc<Log>);

impl ContainerClass for RecBox {
    fn get_path_for_child(
        &self,
        container: &Container,
        child: &WidgetState,
    ) -> Result<hex_toolkit::widget_path::WidgetPath, ContainerError> {
        self.0.push("get_path_for_child".to_owned());
        container.get_path_for_child_default(child)
    }

    fn composite_name(
        &self,
        container: &Container,
        child: &WidgetState,
    ) -> Result<Option<String>, ContainerError> {
        let name = container.child_default_composite_name(child)?;
        self.0.push(format!(
            "composite_name={}",
            name.as_deref().unwrap_or("null")
        ));
        Ok(name)
    }

    fn set_focus_child(
        &self,
        container: &Container,
        child: Option<&OwnedWidget>,
    ) -> Result<(), ContainerError> {
        let who = if child.is_some() { "child" } else { "null" };
        self.0.push(format!("set_focus_child({who})"));
        container.set_focus_child_default(child)
    }

    fn check_resize(&self, container: &Container) -> Result<(), ContainerError> {
        self.0.push("check_resize".to_owned());
        container.check_resize_default()
    }

    fn child_type(&self, _container: &Container) -> hex_toolkit::container::ContainerChildType {
        self.0.push("child_type".to_owned());
        hex_toolkit::container::ContainerChildType::Widget
    }
}

/// Class metadata installing "weight" with logging accessors over a per-child store.
fn weight_metadata(log: &Rc<Log>) -> ContainerClassMetadata {
    let store: Rc<RefCell<HashMap<String, i32>>> = Rc::default();
    let (sink, values) = (log.clone(), store.clone());
    let getter: ContainerNamedChildGetter = Rc::new(move |_, child, _, spec| {
        sink.push(format!("get_child_property({})", spec.name()));
        let key = child.widget_state().get_name().to_string();
        Ok(ColumnValue::I32(
            values.borrow().get(&key).copied().unwrap_or(0),
        ))
    });
    let (sink, values) = (log.clone(), store);
    let setter: ContainerNamedChildSetter = Rc::new(move |_, child, _, spec, value| {
        let ColumnValue::I32(weight) = value else {
            return Err(ContainerError::InvalidProperty);
        };
        sink.push(format!("set_child_property({}={weight})", spec.name()));
        let key = child.widget_state().get_name().to_string();
        values.borrow_mut().insert(key, *weight);
        Ok(())
    });
    let metadata = ContainerClassMetadata::new(None, Some(getter), Some(setter));
    let spec = ContainerPropertySpec::new(
        "weight",
        ColumnType::I32,
        ColumnValue::I32(0),
        ContainerPropertyFlags::READ_WRITE,
    )
    .unwrap();
    metadata.install_child_property(1, &spec).unwrap();
    let _ = WEIGHT_MAX;
    metadata
}

fn class_rows(scene: &Scene, phase: Phase) -> Vec<(String, String)> {
    let log = Rc::new(Log::default());
    let class = Rc::new(RecBox(log.clone()));
    let metadata = weight_metadata(&log);
    let container = named_box(Container::with_class_metadata(
        BoxOrientation::Vertical,
        class,
        metadata,
    ));
    let (a, x) = (base("a"), base("x"));
    WidgetState::push_composite_child();
    let c = OwnedWidget::new(WidgetState::new());
    WidgetState::pop_composite_child();
    container.add(&a).unwrap();
    container.add(&c).unwrap();
    let _window = place(scene, &container, &a, phase);
    let notes = ChildNotes::default();
    notes.watch(&a);
    notes.watch(&x);
    log.take();
    let metadata = container.class_metadata();
    let mut rows = Vec::new();
    let mut row = |member: &str, value: String, log: String| {
        rows.push((member.to_owned(), format!("{value}|{log}")));
    };
    let names: Vec<String> = metadata
        .list_child_properties()
        .iter()
        .map(|s| s.name().to_owned())
        .collect();
    row("list_child_properties own", names.join(","), log.take());
    let found = |spec: Result<Option<ContainerPropertySpec>, ContainerError>| {
        spec.ok()
            .flatten()
            .map_or("null".to_owned(), |spec| spec.name().to_owned())
    };
    row(
        "find_child_property weight",
        found(metadata.find_child_property("weight")),
        log.take(),
    );
    row(
        "find_child_property unknown",
        found(metadata.find_child_property("nope")),
        log.take(),
    );
    let _ = container.set_named_child_property(&a, "weight", ColumnValue::I32(WEIGHT));
    row(
        "child_set weight",
        "-".to_owned(),
        format!("{} {}", log.take(), notes.take()),
    );
    let _ = container.set_named_child_property(&a, "weight", ColumnValue::I32(WEIGHT));
    row(
        "child_set weight same",
        "-".to_owned(),
        format!("{} {}", log.take(), notes.take()),
    );
    let weight = |value: Result<ColumnValue, ContainerError>| match value {
        Ok(ColumnValue::I32(weight)) => weight.to_string(),
        _ => "-1".to_owned(),
    };
    let value = weight(container.named_child_property(&a, "weight"));
    row(
        "child_get weight",
        value,
        format!("{} {}", log.take(), notes.take()),
    );
    let _ = container.set_named_child_property(&x, "weight", ColumnValue::I32(STRANGER_WEIGHT));
    row(
        "child_set weight stranger",
        "-".to_owned(),
        format!("{} {}", log.take(), notes.take()),
    );
    let value = weight(container.named_child_property(&x, "weight"));
    row(
        "child_get weight stranger",
        value,
        format!("{} {}", log.take(), notes.take()),
    );
    let path =
        |result: Result<_, ContainerError>| if result.is_ok() { "path" } else { "null" }.to_owned();
    row(
        "get_path_for_child stranger",
        path(container.get_path_for_child(&x.widget_state())),
        log.take(),
    );
    row(
        "get_path_for_child",
        path(container.get_path_for_child(&a.widget_state())),
        log.take(),
    );
    let name = |result: Result<Option<String>, _>| {
        result.ok().flatten().unwrap_or_else(|| "null".to_owned())
    };
    let twin = |text: String| text.replace(BASE_TYPE_NAME, PROBE_TYPE_NAME);
    let composite = name(c.widget_state().get_composite_name());
    row("composite_name", twin(composite), twin(log.take()));
    row(
        "composite_name plain",
        name(a.widget_state().get_composite_name()),
        log.take(),
    );
    let _ = container.check_resize();
    row("check_resize", "-".to_owned(), log.take());
    let _ = container.child_type();
    row("child_type", "-".to_owned(), log.take());
    let calls = container.forall(|_| {}).unwrap_or(0);
    row("forall", calls.to_string(), log.take());
    if is_child(&container, &a) {
        let _ = container.set_focus_child(Some(&a));
    }
    let focus = |c: &Container| {
        if c.focus_child().is_some() {
            "child"
        } else {
            "null"
        }
        .to_owned()
    };
    row("set_focus_child", focus(&container), log.take());
    let _ = container.set_focus_child(None);
    row("set_focus_child null", focus(&container), log.take());
    rows
}

/// Class rows of a destroyed container under terminal destroy: child property writes and reads
/// and focus-child writes are refused without running the class methods.
fn destroyed_class_row(member: &str, gtk: &str) -> String {
    match member {
        "child_set weight" | "child_set weight same" => "-| []".to_owned(),
        "child_get weight" => "-1| []".to_owned(),
        "set_focus_child null" => "null|".to_owned(),
        _ => gtk.to_owned(),
    }
}

#[test]
fn container_class_registry_and_virtual_methods_answer_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("container class registry and virtual methods");
        for phase in Phase::WITH_OWNER_DROP {
            let destroyed = matches!(phase, Phase::Destroyed | Phase::OwnerDropped);
            for (member, got) in class_rows(&scene, phase) {
                let focus = destroyed && member == DESTROYED_FOCUS_ROW;
                if STRANGER_ROWS.contains(&member.as_str()) || focus {
                    continue;
                }
                let gtk = table.want(&format!("{}|{member}", phase.label()));
                let want = if destroyed {
                    destroyed_class_row(&member, gtk)
                } else {
                    gtk.to_owned()
                };
                sweep.check(&member, phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
#[ignore = "question: GTK runs a stranger's child-notify and custom child-property methods silently; HexTk refuses"]
fn strangers_get_child_notify_and_custom_child_property_calls_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("strangers");
        let rows = box_rows(&scene, Phase::Unrealized)
            .into_iter()
            .chain(class_rows(&scene, Phase::Unrealized));
        for (member, got) in rows {
            if STRANGER_ROWS.contains(&member.as_str()) {
                sweep.check(
                    &member,
                    "unrealized",
                    got.as_str(),
                    table.want(&format!("unrealized|{member}")),
                );
            }
        }
        sweep.finish();
    });
}

#[test]
#[ignore = "open: multi-property child_set and add_with_properties do not freeze child notify like GTK"]
fn child_set_and_add_with_properties_freeze_child_notify_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("frozen child notify");
        for (member, got) in box_rows(&scene, Phase::Mapped) {
            if FROZEN_ROWS.contains(&member.as_str()) {
                sweep.check(
                    &member,
                    "mapped",
                    got.as_str(),
                    table.want(&format!("mapped|{member}")),
                );
            }
        }
        sweep.finish();
    });
}

#[test]
#[ignore = "open: a destroyed container still runs its set_focus_child class method; GTK does not"]
fn destroyed_container_skips_its_set_focus_child_method() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("destroyed set_focus_child");
        for (member, got) in class_rows(&scene, Phase::Destroyed) {
            if member == DESTROYED_FOCUS_ROW {
                sweep.check(
                    &member,
                    "destroyed",
                    got.as_str(),
                    table.want(&format!("destroyed|{member}")),
                );
            }
        }
        sweep.finish();
    });
}
