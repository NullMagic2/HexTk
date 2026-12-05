//! Module: hex_toolkit.tests.verify_gtk.s01.tooltip
//! Purpose: Sweep GtkWidget's query-tooltip signal and class handler and trigger_tooltip_query
//! against GTK 3.24: the signal steps (live, self-disconnect, destroy in a handler, after), the
//! class handler of a mapped and a destroyed widget, and triggers with the pointer elsewhere.
//! Created: 2026-11-30
//! Architecture: probes/tooltip3.out (V/probes/gtk3-s01/tooltip3.c, a TipWidget whose class
//! handler logs and declines). HexTk's query_tooltip stands for the emission on a visible widget
//! with a tooltip (it gates hidden ones, as GTK's tooltip machinery only queries mapped widgets).

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{SignalCase, check_signal};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::tooltip::Tooltip;
use hex_toolkit::widget::{WidgetClass, WidgetState, WidgetTooltipError, WidgetTooltipQuery};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/tooltip3.out");
const KEY_FIELDS: usize = 2;
const QUERY: i32 = 1;
const TRIGGER_WAIT: Duration = Duration::from_millis(150);
/// Terminal destroy: a destroyed widget answers no query, so its class handler does not run
/// (GTK's disposed widget still runs the class closure of a direct emission).
const DESTROYED_QUERY: &str = "calls=0 0";

struct TipWidget(Rc<Cell<u32>>);

impl WidgetClass for TipWidget {
    fn query_tooltip(&self, _query: &WidgetTooltipQuery) -> Result<bool, WidgetTooltipError> {
        self.0.set(self.0.get() + 1);
        Ok(false)
    }
}

fn tip(calls: &Rc<Cell<u32>>) -> WidgetState {
    let widget = WidgetState::with_class(Rc::new(TipWidget(calls.clone())));
    widget.set_tooltip_text(Some("t")).unwrap();
    widget
}

fn query(widget: &WidgetState) -> bool {
    widget
        .query_tooltip(QUERY, QUERY, true, &Tooltip::new())
        .unwrap_or(false)
}

#[test]
fn query_tooltip_dispatches_and_dies_with_the_widget_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("query-tooltip signal");
        let widget = tip(&Rc::default());
        let _placed = scene.place(&OwnedWidget::new(widget.clone()), Phase::Mapped);
        let (connect, off, trigger) = (widget.downgrade(), widget.downgrade(), widget.downgrade());
        let case = SignalCase {
            widget: widget.clone(),
            connect: Box::new(move |hook| {
                let widget = connect.upgrade()?;
                widget
                    .connect_query_tooltip(move |_| {
                        hook();
                        false
                    })
                    .ok()
            }),
            disconnect: Rc::new(move |id| {
                off.upgrade()
                    .is_some_and(|widget| widget.disconnect_query_tooltip(id))
            }),
            trigger: Box::new(move || {
                if let Some(widget) = trigger.upgrade() {
                    query(&widget);
                }
            }),
        };
        check_signal(&mut sweep, &table, "query-tooltip", &case);
        sweep.finish();
    });
}

#[test]
fn query_tooltip_class_handler_runs_for_a_live_widget_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("query_tooltip class handler");
        for phase in [Phase::Mapped, Phase::Destroyed] {
            let calls = Rc::new(Cell::new(0));
            let widget = tip(&calls);
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            let handled = query(&widget);
            let got = format!("calls={} {}", calls.get(), u8::from(handled));
            let mut want = table.want(&format!("vf|{}", phase.label()));
            if phase == Phase::Destroyed {
                want = DESTROYED_QUERY;
            }
            sweep.check("query_tooltip", phase.label(), got.as_str(), want);
        }
        sweep.finish();
    });
}

#[test]
fn trigger_tooltip_query_queries_nothing_without_the_pointer_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("trigger_tooltip_query with the pointer elsewhere");
        for phase in Phase::ALL {
            let widget = tip(&Rc::default());
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            let emissions = Rc::new(Cell::new(0));
            let sink = emissions.clone();
            let _ = widget.connect_query_tooltip(move |_| {
                sink.set(sink.get() + 1);
                false
            });
            let _ = widget.trigger_tooltip_query();
            scene.settle_for(TRIGGER_WAIT);
            let want = table.want(&format!("trigger|{}", phase.label()));
            sweep.check(
                "trigger",
                phase.label(),
                emissions.get().to_string().as_str(),
                want,
            );
        }
        sweep.finish();
    });
}
