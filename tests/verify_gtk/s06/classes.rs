//! Module: hex_toolkit.tests.verify_gtk.s06.classes
//! Purpose: Sweep class-level members through the lifecycle of their instances against GTK 3.24:
//! a container class that handles border width and installs a child property, a widget class
//! with its own accessible type (set at class setup and after instances exist), and a template
//! class set from a resource with a connect function, in every phase.
//! Created: 2026-12-01
//! Architecture: probes/classes6.out (V/probes/gtk3-s06/classes6.c). The probe's S06Early class
//! calls the class members in class_init; HexTk's twin calls them on fresh class metadata before
//! the first instance. Calls after instances exist ("late" rows) are compared in ignored tests:
//! HexTk freezes a class at its first instance, GTK accepts them.

use crate::fixture::on_scenario_stack;
use crate::gtk_s06_support::{Log, Rows};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::accessibility::{Accessible, AccessibleType};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::builder::{BuilderCallback, BuilderResources};
use hex_toolkit::column_store::{ColumnType, ColumnValue};
use hex_toolkit::container::{
    Container, ContainerClass, ContainerClassMetadata, ContainerNamedChildGetter,
    ContainerNamedChildSetter, ContainerPropertyFlags, ContainerPropertySpec,
};
use hex_toolkit::widget::{
    Button, WidgetClass, WidgetState, WidgetStyleClass, WidgetTemplateConnect,
};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::widget_path::WidgetPathTypes;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/classes6.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(30);
const WEIGHT: &str = "s06-weight";
const BORDER: u16 = 5;
const KID_SIDE: i32 = 10;
const UNSET: i32 = -1;
const RESOURCE: &str = "/org/s06/s06.ui";
/// The probe's template resource (ui/s06.ui, compiled into the probe).
const TEMPLATE: &str = "<interface><template class=\"S06Tpl\" parent=\"GtkBox\"><child><object \
    class=\"GtkButton\" id=\"button\"><signal name=\"clicked\" handler=\"on_clicked\"/></object>\
    </child></template></interface>\n";
/// Terminal destroy: a destroyed container refuses child property reads and writes (and emits
/// no child-notify); GTK's disposed container still answers through its class handlers.
const DESTROYED_WEIGHT: &str = "-9|-9|[]|crit=3";
/// Terminal destroy: a destroyed container's size request is refused; GTK's reads 0.
const DESTROYED_WIDTH: &str = "error";
/// Open deviation (ignored test below): GTK drops a widget's accessible when the widget is
/// destroyed and creates a new one on the next get_accessible; HexTk keeps the first one.
const OWNER_GONE: &str = "owner gone";

struct Plain;

impl ContainerClass for Plain {}

struct Base;

impl WidgetClass for Base {}

/// Child property storage of the class handlers, keyed by the child's widget name.
type Weights = Rc<RefCell<HashMap<String, i32>>>;

fn early_metadata(weights: &Weights) -> ContainerClassMetadata {
    let store = weights.clone();
    let getter: ContainerNamedChildGetter = Rc::new(move |_, child, _, _| {
        let name = child.widget_state().get_name().to_string();
        let value = store.borrow().get(&name).copied().unwrap_or(UNSET);
        Ok(ColumnValue::I32(value))
    });
    let store = weights.clone();
    let setter: ContainerNamedChildSetter = Rc::new(move |_, child, _, _, value| {
        if let ColumnValue::I32(value) = value {
            let name = child.widget_state().get_name().to_string();
            store.borrow_mut().insert(name, *value);
        }
        Ok(())
    });
    let metadata = ContainerClassMetadata::new(None, Some(getter), Some(setter));
    metadata.handle_border_width().unwrap();
    let spec = ContainerPropertySpec::new(
        WEIGHT,
        ColumnType::I32,
        ColumnValue::I32(3),
        ContainerPropertyFlags::READ_WRITE,
    )
    .unwrap();
    metadata
        .install_child_properties(&[None, Some(spec)])
        .unwrap();
    metadata
}

/// The probe's cont_new: one 10x10 child and border width 5, shown.
fn container(metadata: &ContainerClassMetadata, name: &str) -> (Container, OwnedWidget) {
    let container = Container::with_class_metadata(
        BoxOrientation::Horizontal,
        Rc::new(Plain),
        metadata.clone(),
    );
    let kid = WidgetState::new();
    kid.set_name(Some(name)).unwrap();
    kid.set_size_request(KID_SIDE, KID_SIDE).unwrap();
    let owned = OwnedWidget::new(kid.clone());
    container.add(&owned).unwrap();
    kid.show().unwrap();
    container.set_border_width(BORDER).unwrap();
    container.widget().show().unwrap();
    (container, owned)
}

fn width(container: &Container) -> String {
    container
        .widget()
        .get_preferred_width()
        .map_or("error".to_owned(), |size| size.minimum.to_string())
}

const PHASES: [Phase; 4] = [
    Phase::Unrealized,
    Phase::Mapped,
    Phase::Hidden,
    Phase::Destroyed,
];

#[test]
fn container_class_border_and_child_properties_follow_instances_through_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s06_support::Closer::new(&scene);
        let mut sweep = Sweep::new("container class members across instances");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let weights: Weights = Rc::default();
        let metadata = early_metadata(&weights);
        for (index, phase) in PHASES.into_iter().enumerate() {
            let (container, kid) = container(&metadata, &format!("kid{index}"));
            let _placed = scene.place(&OwnedWidget::new(container.clone()), phase);
            scene.settle_for(SETTLE);
            let key = format!("cont|early {} width", phase.label());
            if phase == Phase::Destroyed {
                rows.check_named(&key, width(&container), DESTROYED_WIDTH);
            } else {
                rows.check(&key, width(&container));
            }
            let log = Log::default();
            let sink = log.clone();
            let _ = kid.widget_state().connect_child_notify(move |notice| {
                sink.push(format!("cn:{}", notice.property));
            });
            let read = |crit: &Cell<usize>| match container.named_child_property(&kid, WEIGHT) {
                Ok(ColumnValue::I32(value)) => value.to_string(),
                _ => {
                    crit.set(crit.get() + 1);
                    "-9".to_owned()
                }
            };
            let crit = Cell::new(0);
            let before = read(&crit);
            if container
                .set_named_child_property(&kid, WEIGHT, ColumnValue::I32(7))
                .is_err()
            {
                crit.set(crit.get() + 1);
            }
            let after = read(&crit);
            let got = format!("{before}|{after}|{}|crit={}", log.take(), crit.get());
            let key = format!("cont|early {} weight", phase.label());
            if phase == Phase::Destroyed {
                rows.check_named(&key, got, DESTROYED_WEIGHT);
            } else {
                rows.check(&key, got);
            }
        }
        sweep.finish();
    });
}

#[test]
#[ignore = "question: GTK lets handle_border_width and install_child_property run on a class \
            whose instances exist (instances made before see both); HexTk freezes class metadata \
            at its first instance and refuses (container.rs ContainerClassMetadata)"]
fn container_class_members_called_after_instances_exist_reach_them_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("container class members after instances");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let metadata = ContainerClassMetadata::new(None, None, None);
        let (before, _) = container(&metadata, "late0");
        rows.check("cont|late before call width", width(&before));
        let spec = ContainerPropertySpec::new(
            WEIGHT,
            ColumnType::I32,
            ColumnValue::I32(3),
            ContainerPropertyFlags::READ_WRITE,
        )
        .unwrap();
        let crit = usize::from(metadata.handle_border_width().is_err())
            + usize::from(
                metadata
                    .install_child_properties(&[None, Some(spec)])
                    .is_err(),
            );
        rows.check("cont|late call", format!("crit={crit}"));
        let _ = before.widget().queue_resize();
        rows.check("cont|late made before width", width(&before));
        let found = matches!(metadata.find_child_property(WEIGHT), Ok(Some(_)));
        rows.check(
            "cont|late made before find",
            if found { "found" } else { "null" },
        );
        let (after, _) = container(&metadata, "late1");
        rows.check("cont|late made after width", width(&after));
        sweep.finish();
    });
}

/// A widget class deriving its own accessible type, whose factory logs each creation.
fn accessible_class(
    types: &WidgetPathTypes,
    name: &str,
    log: &Log,
) -> (WidgetStyleClass, AccessibleType) {
    let root = WidgetState::new().style_class();
    let class = WidgetStyleClass::new(types, name, "widget", Some(&root)).unwrap();
    let sink = log.clone();
    let derived = class.accessible_type().derive(move || {
        sink.push("acc-created");
        Ok(Accessible::default())
    });
    (class, derived)
}

fn accessible_kind(widget: &WidgetState, derived: &AccessibleType) -> String {
    match widget.get_accessible() {
        Ok(accessible) => {
            let own = accessible
                .accessible_type()
                .is_some_and(|type_| type_.is_a(derived));
            if own { "s06" } else { "base" }.to_owned()
        }
        Err(_) => "null".to_owned(),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum AccessibleRows {
    Setup,
    OwnerGone,
    Late,
}

fn accessible_rows(which: AccessibleRows) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s06_support::Closer::new(&scene);
        let mut sweep = Sweep::new("accessible type across instances");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let types = WidgetPathTypes::new();
        let log = Log::default();
        let (class, derived) = accessible_class(&types, "S06AccW", &log);
        class.set_accessible_type(&derived).unwrap();
        let instance = || WidgetState::with_style_class(Rc::new(Base), class.clone());
        if which != AccessibleRows::Late {
            for phase in PHASES {
                let widget = instance();
                let placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
                scene.settle_for(SETTLE);
                log.take();
                let label = phase.label();
                let kind = accessible_kind(&widget, &derived);
                let first = format!("{kind}|{}|crit=0", log.take());
                let kind = accessible_kind(&widget, &derived);
                let again = format!("{kind}|{}", log.take());
                drop(placed);
                let kind = accessible_kind(&widget, &derived);
                let gone = format!("{kind}|{}", log.take());
                // A toplevel's destroy destroys its child (mapped and hidden rows).
                let destroys = matches!(phase, Phase::Mapped | Phase::Hidden);
                if which == AccessibleRows::Setup {
                    rows.check(&format!("acc|class_init {label}"), first);
                    rows.check(&format!("acc|class_init {label} again"), again);
                    if !destroys {
                        rows.check(&format!("acc|class_init {label} {OWNER_GONE}"), gone);
                    }
                } else if destroys {
                    rows.check(&format!("acc|class_init {label} {OWNER_GONE}"), gone);
                }
            }
            sweep.finish();
            return;
        }
        let (late_class, late_derived) = accessible_class(&types, "S06AccLate", &log);
        let late_instance = || WidgetState::with_style_class(Rc::new(Base), late_class.clone());
        let asked = late_instance();
        let kind = accessible_kind(&asked, &late_derived);
        rows.check("acc|late asked before", format!("{kind}|{}", log.take()));
        let unasked = late_instance();
        let crit = usize::from(late_class.set_accessible_type(&late_derived).is_err());
        rows.check("acc|late call", format!("crit={crit}"));
        let kind = accessible_kind(&asked, &late_derived);
        rows.check(
            "acc|late asked before again",
            format!("{kind}|{}", log.take()),
        );
        let kind = accessible_kind(&unasked, &late_derived);
        rows.check(
            "acc|late made before unasked",
            format!("{kind}|{}", log.take()),
        );
        let after = late_instance();
        let kind = accessible_kind(&after, &late_derived);
        rows.check("acc|late made after", format!("{kind}|{}", log.take()));
        // "late destroyed after" is the OwnerGone deviation (a fresh accessible after destroy).
        sweep.finish();
    });
}

#[test]
fn accessible_types_set_at_class_setup_reach_instances_in_every_phase_like_gtk() {
    accessible_rows(AccessibleRows::Setup);
}

#[test]
fn accessible_types_set_after_instances_reach_only_unasked_and_later_ones_like_gtk() {
    accessible_rows(AccessibleRows::Late);
}

#[test]
#[ignore = "open: GTK drops a widget's accessible at destroy and get_accessible then creates a \
            new one of the class type; HexTk keeps the first accessible after destroy \
            (widget/tooltip.rs get_accessible_default, the other job's file)"]
fn a_destroyed_widget_gets_a_fresh_accessible_like_gtk() {
    accessible_rows(AccessibleRows::OwnerGone);
}

/// Logs "free:<tag>" when the connect function holding it is released (GTK's destroy notify).
struct Freed(Log, &'static str);

impl Drop for Freed {
    fn drop(&mut self) {
        self.0.push(format!("free:{}", self.1));
    }
}

fn connect_function(log: &Log, tag: &'static str, clicks: &Rc<Cell<u32>>) -> WidgetTemplateConnect {
    let freed = Freed(log.clone(), tag);
    let (sink, clicks) = (log.clone(), clicks.clone());
    Rc::new(move |_, description| {
        let _ = &freed;
        sink.push(format!(
            "{tag}:{}:{}",
            description.signal, description.handler
        ));
        let clicks = clicks.clone();
        let callback: BuilderCallback = Rc::new(move |_| clicks.set(clicks.get() + 1));
        Ok(callback)
    })
}

struct TemplateClass {
    class: WidgetStyleClass,
    log: Log,
    clicks: Rc<Cell<u32>>,
}

fn template_class() -> TemplateClass {
    let box_class = WidgetBox::new(BoxOrientation::Vertical, 0)
        .widget()
        .style_class();
    let types = WidgetPathTypes::new();
    let class = WidgetStyleClass::new(&types, "S06Tpl", "box", Some(&box_class)).unwrap();
    let resources = BuilderResources::new([(RESOURCE.to_owned(), TEMPLATE.to_owned())]).unwrap();
    class
        .set_template_from_resource(RESOURCE, &resources)
        .unwrap();
    class
        .bind_template_child_full("button", false, None)
        .unwrap();
    let log = Log::default();
    let clicks = Rc::new(Cell::new(0));
    class
        .set_connect_func(Some(connect_function(&log, "A", &clicks)))
        .unwrap();
    TemplateClass { class, log, clicks }
}

fn instance(template: &TemplateClass) -> WidgetBox {
    let instance = WidgetBox::with_style_class(BoxOrientation::Vertical, 0, template.class.clone());
    let _ = instance.widget().init_template();
    instance
}

fn template_state(template: &TemplateClass, instance: &WidgetBox) -> String {
    let children = instance.snapshot().children.len();
    let button = instance
        .widget()
        .get_template_child(&template.class, "button")
        .ok()
        .flatten()
        .and_then(|object| object.widget_ref::<Button>().cloned());
    template.clicks.set(0);
    if let Some(button) = &button {
        let _ = button.clicked();
    }
    format!(
        "children={children} button={} clicks={}",
        if button.is_some() { "found" } else { "null" },
        template.clicks.get()
    )
}

#[test]
fn resource_templates_connect_their_signals_through_the_class_function_in_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s06_support::Closer::new(&scene);
        let mut sweep = Sweep::new("template from resource with a connect function");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let template = template_class();
        for phase in PHASES {
            template.log.take();
            let made = instance(&template);
            let connected = template.log.take();
            let _placed = scene.place(&OwnedWidget::new(made.clone()), phase);
            scene.settle_for(SETTLE);
            let state = template_state(&template, &made);
            rows.check(
                &format!("tpl|{}", phase.label()),
                format!("{connected}|{state}|{}", template.log.take()),
            );
        }
        let resources =
            BuilderResources::new([(RESOURCE.to_owned(), TEMPLATE.to_owned())]).unwrap();
        let second = template
            .class
            .set_template_from_resource(RESOURCE, &resources);
        rows.check(
            "tpl|second template",
            format!("crit={}", usize::from(second.is_err())),
        );
        sweep.finish();
    });
}

#[test]
#[ignore = "question: GTK replaces a template class's connect function after instances exist \
            (freeing the old data at once) and later instances use the new one; HexTk freezes the \
            template class at its first instance and refuses (widget/mod.rs set_connect_func)"]
fn a_connect_function_replaced_after_instances_serves_later_instances_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("connect function replaced after instances");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let template = template_class();
        let _first = instance(&template);
        template.log.take();
        let replaced = template.class.set_connect_func(Some(connect_function(
            &template.log,
            "B",
            &template.clicks,
        )));
        rows.check(
            "tpl|replace after instances",
            format!(
                "{}|crit={}",
                template.log.take(),
                usize::from(replaced.is_err())
            ),
        );
        let made = instance(&template);
        let connected = template.log.take();
        rows.check(
            "tpl|made after replace",
            format!("{connected}|{}", template_state(&template, &made)),
        );
        sweep.finish();
    });
}
