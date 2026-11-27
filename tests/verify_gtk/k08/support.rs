//! Module: hex_toolkit.tests.verify_gtk.k08.support
//! Purpose: Share the gtk-k08 signal steps, destroyed-row lookup and value printers of the
//! button, range and simple-control sweeps.
//! Created: 2026-11-23
//! Architecture: The probes (V/probes/gtk-k08/*.c) print "key|key|values" rows. Signal rows
//! follow the k01 steps on a mapped widget: live (one run), self-off (a handler that
//! disconnects itself runs once over two triggers), destroy (a handler that destroys the
//! widget, then a second handler: GTK runs only the first) and after (no handler runs once the
//! widget is destroyed). Closures hold weak handles, so a step never keeps the widget alive.

use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::WidgetState;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The key fields of the gtk-k08 probe rows.
pub const KEY_FIELDS: usize = 2;

/// A handler body handed to a signal's connect.
pub type Hook = Rc<dyn Fn()>;

/// One signal of one widget, driven through the k01 signal steps.
pub struct SignalCase {
    pub widget: WidgetState,
    /// Connects the hook to the signal; None when the widget refuses the connection.
    pub connect: Box<dyn Fn(Hook) -> Option<HandlerId>>,
    pub disconnect: Rc<dyn Fn(HandlerId) -> bool>,
    pub trigger: Box<dyn Fn()>,
}

/// Runs live, self-off, destroy and after and returns (step, counts) as the probes print them.
pub fn signal_steps(case: &SignalCase) -> Vec<(&'static str, String)> {
    let runs = Rc::new(Cell::new(0));
    let sink = runs.clone();
    let id = (case.connect)(Rc::new(move || sink.set(sink.get() + 1)));
    (case.trigger)();
    let mut rows = vec![("live", runs.get().to_string())];
    if let Some(id) = id {
        (case.disconnect)(id);
    }
    runs.set(0);
    let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
    let (sink, slot, disconnect) = (runs.clone(), own.clone(), case.disconnect.clone());
    let id = (case.connect)(Rc::new(move || {
        sink.set(sink.get() + 1);
        if let Some(id) = slot.get() {
            disconnect(id);
        }
    }));
    own.set(id);
    (case.trigger)();
    (case.trigger)();
    rows.push(("self-off", runs.get().to_string()));
    runs.set(0);
    let second = Rc::new(Cell::new(0));
    let (sink, weak) = (runs.clone(), case.widget.downgrade());
    (case.connect)(Rc::new(move || {
        sink.set(sink.get() + 1);
        if let Some(widget) = weak.upgrade() {
            widget.destroy();
        }
    }));
    let sink = second.clone();
    (case.connect)(Rc::new(move || sink.set(sink.get() + 1)));
    (case.trigger)();
    rows.push(("destroy", format!("{},{}", runs.get(), second.get())));
    runs.set(0);
    second.set(0);
    (case.trigger)();
    rows.push(("after", format!("{},{}", runs.get(), second.get())));
    rows
}

/// Compares a signal's steps with the probe's "signal|<name> <step>" rows.
pub fn check_signal(sweep: &mut Sweep, table: &ProbeTable, name: &str, case: &SignalCase) {
    for (step, got) in signal_steps(case) {
        let want = table.want(&format!("signal|{name} {step}"));
        sweep.check(name, step, format!("{got}|").as_str(), want);
    }
}

/// The destroyed row of a member when HexTk's terminal destroy replaces GTK's, else GTK's.
pub fn destroyed_or<'a>(rows: &'a [(&'a str, &'a str)], member: &str, gtk: &'a str) -> &'a str {
    rows.iter()
        .find(|(name, _)| *name == member)
        .map_or(gtk, |(_, row)| row)
}

/// The refused write of a destroyed widget's property: the default read twice, silent.
pub fn refused(want: &str) -> String {
    let default = want.split('|').next().unwrap_or_default();
    format!("{default}|{default}|[]|[]")
}

pub fn flag(value: bool) -> String {
    value.to_string()
}

pub fn text(value: Option<&str>) -> String {
    value.unwrap_or("null").to_owned()
}

/// Ordered names of any signals a test records; clones share one log.
#[derive(Clone, Default)]
pub struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    pub fn push(&self, name: &str) {
        self.0.borrow_mut().push(name.to_owned());
    }

    /// The names recorded since the last take, as the probes print them: "[a,b]".
    pub fn take(&self) -> String {
        let names: Vec<String> = self.0.borrow_mut().drain(..).collect();
        format!("[{}]", names.join(","))
    }

    /// A hook that records one name.
    pub fn hook(&self, name: &'static str) -> impl Fn() + 'static {
        let log = self.clone();
        move || log.push(name)
    }
}
