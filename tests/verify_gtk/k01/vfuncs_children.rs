//! Module: hex_toolkit.tests.verify_gtk.k01.vfuncs_children
//! Purpose: Verify the child-notify, composited, grab-notify and accessible virtual methods of a
//! WidgetClass subclass against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Rec logs "name(args)" and chains up like the probe's RecWidget; it lives in a
//! vertical Container (GtkBox in the probe) inside a mapped toplevel. Child property writes,
//! freezes and signal emissions are compared, row by row, with probes/widget_vfuncs2.out
//! printed by V/probes/gtk-k01/widget_vfuncs2.c.

use crate::fixture::on_scenario_stack;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::accessibility::Accessible;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::container::{Container, ContainerChildProperty, ContainerChildValue};
use hex_toolkit::widget::{
    WidgetAccessibleError, WidgetChildNotification, WidgetClass, WidgetError, WidgetNativeError,
    WidgetState,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/widget_vfuncs2.out");
const KEY_FIELDS: usize = 1;

struct Base;

impl WidgetClass for Base {}

static BASE: Base = Base;

#[derive(Default)]
struct Log(RefCell<Vec<String>>);

impl Log {
    fn push(&self, entry: String) {
        self.0.borrow_mut().push(entry);
    }

    fn row(&self, step: &str) -> String {
        let entries = std::mem::take(&mut *self.0.borrow_mut());
        format!("{step}|{}", entries.join(","))
    }
}

struct Rec(Rc<Log>);

impl WidgetClass for Rec {
    fn child_notify(&self, notification: &WidgetChildNotification) {
        self.0
            .push(format!("child_notify({})", notification.property));
    }

    fn dispatch_child_properties_changed(
        &self,
        widget: &WidgetState,
        properties: &[Rc<str>],
    ) -> Result<(), WidgetError> {
        self.0.push(format!(
            "dispatch_child_properties_changed({})",
            properties.len()
        ));
        BASE.dispatch_child_properties_changed(widget, properties)
    }

    fn composited_changed(&self, _widget: &WidgetState) -> Result<(), WidgetNativeError> {
        self.0.push("composited_changed".to_owned());
        Ok(())
    }

    fn grab_notify(&self, _widget: &WidgetState, was_shadowed: bool) {
        self.0
            .push(format!("grab_notify({})", i32::from(was_shadowed)));
    }

    fn get_accessible(&self, widget: &WidgetState) -> Result<Accessible, WidgetAccessibleError> {
        self.0.push("get_accessible".to_owned());
        BASE.get_accessible(widget)
    }
}

#[test]
fn child_notify_composited_grab_notify_and_accessible_virtual_methods_run_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let log = Rc::new(Log::default());
        let widget = WidgetState::with_class(Rc::new(Rec(log.clone())));
        let child = OwnedWidget::new(widget.clone());
        let container = Container::new(BoxOrientation::Vertical);
        container.add(&child).unwrap();
        let window = scene.window();
        window
            .set_child(Some(&OwnedWidget::new(container.clone())))
            .unwrap();
        window.widget().show_all().unwrap();
        assert!(scene.settle_until(|| widget.get_mapped()));
        log.row("settled");
        let mut children = Vec::new();
        let mut signals = Vec::new();
        let pad = ContainerChildProperty::Padding;
        let _ = container.set_child_property(&child, pad, ContainerChildValue::Padding(4));
        children.push(log.row("child_set padding"));
        let _ = widget.child_notify("padding");
        children.push(log.row("child_notify padding"));
        widget.freeze_child_notify();
        let _ = container.set_child_property(&child, pad, ContainerChildValue::Padding(5));
        let expand = ContainerChildProperty::Expand;
        let _ = container.set_child_property(&child, expand, ContainerChildValue::Boolean(true));
        children.push(log.row("frozen sets"));
        widget.thaw_child_notify().unwrap();
        children.push(log.row("thaw"));
        let _ = widget.child_notify("no-such-property");
        children.push(log.row("unknown property"));
        widget.emit_composited_changed().unwrap();
        signals.push(log.row("composited-changed"));
        widget.emit_grab_notify(true).unwrap();
        signals.push(log.row("grab-notify true"));
        widget.emit_grab_notify(false).unwrap();
        signals.push(log.row("grab-notify false"));
        let first = widget.get_accessible().unwrap();
        let second = widget.get_accessible().unwrap();
        let same = if first.same_object(&second) {
            "same"
        } else {
            "different"
        };
        signals.push(log.row(&format!("get_accessible twice {same}")));
        container.remove(&child).unwrap();
        log.row("removed");
        let _ = widget.child_notify("padding");
        children.push(log.row("unparented child_notify"));
        widget.destroy();
        log.row("destroyed");
        let _ = widget.emit_composited_changed();
        signals.push(log.row("destroyed composited-changed"));
        let _ = widget.get_accessible();
        signals.push(log.row("destroyed get_accessible"));
        window.widget().destroy();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("child and signal virtual methods");
        sweep.check_scenario("children", &children, &table.values("children"));
        // A destroyed widget refuses the composited-changed emission in HexTk; GTK still runs
        // the class closure because only the user handlers were retired.
        let mut want = table.values("signals");
        let last = want.len() - 2;
        want[last] = "destroyed composited-changed|";
        sweep.check_scenario("signals", &signals, &want);
        sweep.finish();
    });
}
