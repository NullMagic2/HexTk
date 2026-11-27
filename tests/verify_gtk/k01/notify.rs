//! Module: hex_toolkit.tests.verify_gtk.k01.notify
//! Purpose: Verify GtkWidget notify dispatch, freezing and reentrant handlers against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Handlers record "handler:property" into one log; each scenario's log is
//! compared with probes/widget_notify.out, printed by V/probes/gtk-k01/widget_notify.c with the
//! same handlers on a ProbeWidget. GObject rules apply: handlers in connection order, detailed
//! handlers among them, after handlers last, freezes merging and reversing the queue.

use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::WidgetState;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/widget_notify.out");
const KEY_FIELDS: usize = 1;

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn note(&self, who: &str, property: &str) {
        self.0.borrow_mut().push(format!("{who}:{property}"));
    }

    fn take(&self) -> String {
        std::mem::take(&mut *self.0.borrow_mut()).join(",")
    }

    /// A handler that only records itself.
    fn recorder(
        &self,
        widget: &WidgetState,
        who: &'static str,
        detail: Option<&'static str>,
    ) -> HandlerId {
        let log = self.clone();
        widget.connect_notify(detail, move |event| log.note(who, event.name))
    }
}

fn compare(rows: Vec<(&str, String)>) {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("notify scenarios");
    for (scenario, got) in rows {
        sweep.check(scenario, "notify", got.as_str(), table.want(scenario));
    }
    sweep.finish();
}

#[test]
fn notify_handlers_run_in_connection_order_with_detailed_and_after_handlers() {
    let (widget, log) = (WidgetState::new(), Log::default());
    log.recorder(&widget, "a", None);
    let sink = log.clone();
    widget.connect_notify_after(None, move |event| sink.note("after", event.name));
    log.recorder(&widget, "b", Some("name"));
    let mut rows = Vec::new();
    widget.set_name(Some("one")).unwrap();
    rows.push(("order", log.take()));
    widget.set_sensitive(false).unwrap();
    rows.push(("detail filter", log.take()));
    compare(rows);
}

#[test]
fn frozen_notifications_merge_reverse_and_wait_for_the_outermost_thaw() {
    let (widget, log) = (WidgetState::new(), Log::default());
    log.recorder(&widget, "a", None);
    let sink = log.clone();
    widget.connect_notify_after(None, move |event| sink.note("after", event.name));
    log.recorder(&widget, "b", Some("name"));
    widget.set_name(Some("one")).unwrap();
    widget.set_sensitive(false).unwrap();
    log.take();
    let mut rows = Vec::new();
    let freeze = widget.freeze_notify();
    widget.set_name(Some("two")).unwrap();
    widget.set_name(Some("three")).unwrap();
    widget.set_can_focus(true).unwrap();
    rows.push(("frozen", log.take()));
    drop(freeze);
    rows.push(("thawed", log.take()));
    let outer = widget.freeze_notify();
    let inner = widget.freeze_notify();
    widget.set_name(Some("four")).unwrap();
    drop(inner);
    rows.push(("nested freeze inner thaw", log.take()));
    drop(outer);
    rows.push(("nested freeze outer thaw", log.take()));
    compare(rows);
}

#[test]
fn reentrant_notify_handlers_set_disconnect_and_block_like_gobject() {
    let mut rows = Vec::new();
    let (widget, log) = (WidgetState::new(), Log::default());
    let (sink, weak) = (log.clone(), widget.downgrade());
    widget.connect_notify(None, move |event| {
        sink.note("setter", event.name);
        if event.name == "name" {
            if let Some(widget) = weak.upgrade() {
                widget.set_sensitive(false).unwrap();
            }
        }
    });
    log.recorder(&widget, "a", None);
    widget.set_name(Some("x")).unwrap();
    rows.push(("handler sets another property", log.take()));

    let (widget, log) = (WidgetState::new(), Log::default());
    let own: Rc<RefCell<Option<HandlerId>>> = Rc::default();
    let (sink, weak, slot) = (log.clone(), widget.downgrade(), own.clone());
    let id = widget.connect_notify(None, move |event| {
        sink.note("self-off", event.name);
        if let (Some(widget), Some(id)) = (weak.upgrade(), slot.borrow_mut().take()) {
            widget.disconnect_notify(id);
        }
    });
    own.replace(Some(id));
    log.recorder(&widget, "a", None);
    widget.set_name(Some("x")).unwrap();
    widget.set_name(Some("y")).unwrap();
    rows.push(("handler disconnects itself", log.take()));

    let (widget, log) = (WidgetState::new(), Log::default());
    let later: Rc<RefCell<Option<HandlerId>>> = Rc::default();
    let (sink, weak, slot) = (log.clone(), widget.downgrade(), later.clone());
    widget.connect_notify(None, move |event| {
        sink.note("blocker", event.name);
        if let (Some(widget), Some(id)) = (weak.upgrade(), *slot.borrow()) {
            widget.set_notify_handler_blocked(id, true);
        }
    });
    later.replace(Some(log.recorder(&widget, "b", None)));
    widget.set_name(Some("x")).unwrap();
    rows.push(("handler blocks a later one", log.take()));
    compare(rows);
}

#[test]
fn a_notify_handler_destroying_the_widget_ends_the_emission_and_later_ones() {
    let (widget, log) = (WidgetState::new(), Log::default());
    let (sink, weak) = (log.clone(), widget.downgrade());
    widget.connect_notify(None, move |event| {
        sink.note("destroyer", event.name);
        if let Some(widget) = weak.upgrade() {
            widget.destroy();
        }
    });
    log.recorder(&widget, "a", None);
    let mut rows = Vec::new();
    widget.set_name(Some("x")).unwrap();
    rows.push(("handler destroys the widget", log.take()));
    let _ = widget.set_name(Some("y"));
    rows.push(("after destroy", log.take()));
    compare(rows);
}
