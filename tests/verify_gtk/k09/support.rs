//! Module: hex_toolkit.tests.verify_gtk.k09.support
//! Purpose: Share the gtk-k09 named children, notify and child-notify log and row lookup of
//! the layout container sweeps.
//! Created: 2026-11-23
//! Architecture: The probes (V/probes/gtk-k09/*.c) print "key|key|values" rows and log notify
//! names of the class's properties as "n:<name>" and child-notify names of named children as
//! "c:<child>:<property>", in emission order. A kid is the C kit's ProbeWidget twin: a plain
//! shown WidgetState with a name whose child-notify feeds the same log.

use crate::gtk_k08_support::Log;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;

/// The key fields of the gtk-k09 probe rows.
pub const KEY_FIELDS: usize = 2;

/// A shown, named child that logs its child-notify emissions as "c:<name>:<property>".
pub fn kid(name: &'static str, log: &Log) -> OwnedWidget {
    let widget = WidgetState::new();
    widget.set_name(Some(name)).unwrap();
    widget.show().unwrap();
    let sink = log.clone();
    widget
        .connect_child_notify(move |event| sink.push(&format!("c:{name}:{}", event.property)))
        .unwrap();
    OwnedWidget::new(widget)
}

/// Logs "n:<name>" for every notify of the allowed property names.
pub fn watch(widget: &WidgetState, allowed: &'static [&'static str], log: &Log) {
    let sink = log.clone();
    widget.connect_notify(None, move |event| {
        if allowed.contains(&event.name) {
            sink.push(&format!("n:{}", event.name));
        }
    });
}

/// Child names in order, "a,b", or "-" for none, as the probes' kids().
pub fn names<'a>(children: impl IntoIterator<Item = &'a WidgetState>) -> String {
    let names: Vec<String> = children
        .into_iter()
        .map(|child| child.get_name().to_string())
        .collect();
    if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    }
}

/// The widget's name, or "null", as the probes' wname().
pub fn wname(widget: Option<&WidgetState>) -> String {
    widget.map_or_else(|| "null".to_owned(), |w| w.get_name().to_string())
}

pub fn b01(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

/// Whether a child has a container parent, as the probes print it.
pub fn parented(child: &OwnedWidget) -> &'static str {
    if child.widget_state().container_parent().is_some() {
        "parented"
    } else {
        "orphan"
    }
}

/// The public children of a container in GTK's foreach order (gtk_container_get_children),
/// or "-" when it has none or refuses (destroyed).
pub fn public_kids(widget: &WidgetState) -> String {
    let children = widget
        .owned_body()
        .and_then(|owned| owned.children().ok())
        .unwrap_or_default();
    let states: Vec<WidgetState> = children.iter().map(OwnedWidget::widget_state).collect();
    names(&states)
}
