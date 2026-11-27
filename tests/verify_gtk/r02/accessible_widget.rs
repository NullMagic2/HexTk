//! Module: hex_toolkit.tests.verify_gtk.r02.accessible_widget
//! Purpose: Verify GtkAccessible's widget binding and its widget_set, widget_unset and
//! connect_widget_destroyed class handlers (set, same, replace, clear, destroy of the bound
//! widget with and without the destroy connection), the defunct state and the widget notify,
//! against GTK 3.24.
//! Created: 2026-11-26
//! Architecture: A logging AccessibleClass chains up to the default handlers, as the probe's
//! GtkAccessible subclass (probes/accessible_widget.out from
//! V/probes/gtk2-r02/accessible_widget.c). widget-changed stands for GObject's widget notify.

use crate::gtk_r02_support::{tag, tagged};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::accessibility::{Accessible, AccessibleClass, CellAccessibleError};
use hex_toolkit::widget::{Label, WidgetState};
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/accessible_widget.out");
const KEY_FIELDS: usize = 2;

type Log = Rc<RefCell<Vec<String>>>;

struct LogClass(Log);

impl AccessibleClass for LogClass {
    fn widget_set(&self, accessible: &Accessible) -> Result<(), CellAccessibleError> {
        self.0.borrow_mut().push("class:widget_set".to_owned());
        accessible.notify_defunct(false);
        Ok(())
    }

    fn widget_unset(&self, accessible: &Accessible) -> Result<(), CellAccessibleError> {
        self.0.borrow_mut().push("class:widget_unset".to_owned());
        accessible.notify_defunct(true);
        Ok(())
    }

    fn connect_widget_destroyed(&self, accessible: &Accessible) -> Result<(), CellAccessibleError> {
        self.0
            .borrow_mut()
            .push("class:connect_widget_destroyed".to_owned());
        accessible.connect_widget_destroyed_default();
        Ok(())
    }
}

#[test]
fn accessible_widget_binding_runs_its_class_handlers_and_notifies_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let log: Log = Rc::default();
    let accessible = Accessible::with_class(Rc::new(LogClass(log.clone())));
    let notes: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let sink = notes.clone();
    accessible.connect_widget_changed(move |_| sink.borrow_mut().push("widget"));
    let (l1, l2) = (Label::new("1"), Label::new("2"));
    let (t1, t2) = (tag(l1.widget()), tag(l2.widget()));
    let who = |widget: Option<WidgetState>| match widget {
        None => "null",
        Some(w) if tagged(&w, &t1) => "l1",
        Some(w) if tagged(&w, &t2) => "l2",
        Some(_) => "other",
    };
    let mut sweep = Sweep::new("accessible widget");
    let row = |sweep: &mut Sweep, step: &str| {
        let defunct = if accessible.is_defunct() {
            "defunct"
        } else {
            "live"
        };
        let got = format!(
            "[{}]|{} {defunct}|[{}]",
            log.take().join(","),
            who(accessible.get_widget()),
            notes.take().join(",")
        );
        sweep.check(
            step,
            "accessible",
            got.as_str(),
            table.want(&format!("accessible|{step}")),
        );
    };
    row(&mut sweep, "new");
    let _ = accessible.set_widget(Some(l1.widget()));
    row(&mut sweep, "set l1");
    let _ = accessible.set_widget(Some(l1.widget()));
    row(&mut sweep, "set l1 again");
    let _ = accessible.set_widget(Some(l2.widget()));
    row(&mut sweep, "set l2");
    let _ = accessible.connect_widget_destroyed();
    row(&mut sweep, "connect_widget_destroyed");
    let _ = accessible.set_widget(None);
    row(&mut sweep, "set null");
    let _ = accessible.set_widget(None);
    row(&mut sweep, "set null again");
    let _ = accessible.connect_widget_destroyed();
    row(&mut sweep, "connect_widget_destroyed without widget");
    let _ = accessible.set_widget(Some(l1.widget()));
    log.take();
    notes.take();
    l1.widget().destroy();
    row(&mut sweep, "destroy bound widget");
    let _ = accessible.set_widget(Some(l2.widget()));
    let _ = accessible.connect_widget_destroyed();
    log.take();
    notes.take();
    l2.widget().destroy();
    row(&mut sweep, "destroy connected widget");
    sweep.finish();
}
