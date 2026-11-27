//! Module: hex_toolkit.tests.verify_gtk.k03.spin_vfuncs
//! Purpose: Prove which GtkSpinButton class handlers (input, output, value_changed, wrapped,
//! change_value) the public calls run, in order, in the unrealized, mapped and destroyed
//! phases, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: A logging SpinButtonClass keeps the inherited defaults (input/output not
//! handled, change_value chained), as the C probe's subclass (probes/spin_vfuncs.out from
//! V/probes/gtk-k03/spin_vfuncs.c); range 0..100, step 1, wrap on. Scroll types print as GTK's
//! GtkScrollType integers.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::range::RangeAction;
use hex_toolkit::spin_button::{
    SpinButton, SpinButtonChangeValue, SpinButtonClass, SpinButtonError, SpinButtonInput,
    SpinButtonInputQuery, SpinButtonOutput, SpinButtonOutputQuery, SpinButtonSnapshot, SpinType,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/spin_vfuncs.out");
const KEY_FIELDS: usize = 2;
const PHASES: [Phase; 3] = [Phase::Unrealized, Phase::Mapped, Phase::Destroyed];
const UPPER: f64 = 100.0;
/// Destroyed rows (terminal destroy): every value change is refused, so no class handler runs;
/// the text is the disposed entry's empty buffer, which refuses typed text too.
const DESTROYED_ROWS: [(&str, &str); 7] = [
    ("set_value", "[]|0.000 "),
    ("set_value same", "[]|0.000 "),
    ("update", "[]|0.000 "),
    ("change-value step", "[]|0.000 "),
    ("change-value page", "[]|0.000 "),
    ("spin wraps", "[]|0.000 "),
    ("set_digits", "[]|0.000 "),
];

fn scroll_type(action: RangeAction) -> i32 {
    match action {
        RangeAction::None => 0,
        RangeAction::Jump => 1,
        RangeAction::StepBackward => 2,
        RangeAction::StepForward => 3,
        RangeAction::PageBackward => 4,
        RangeAction::PageForward => 5,
        RangeAction::StepUp => 6,
        RangeAction::StepDown => 7,
        RangeAction::PageUp => 8,
        RangeAction::PageDown => 9,
        RangeAction::StepLeft => 10,
        RangeAction::StepRight => 11,
        RangeAction::PageLeft => 12,
        RangeAction::PageRight => 13,
        RangeAction::Start => 14,
        RangeAction::End => 15,
    }
}

struct LoggingSpinClass(Rc<RefCell<Vec<String>>>);

impl SpinButtonClass for LoggingSpinClass {
    fn input(&self, _spin: &SpinButton, _query: &SpinButtonInputQuery) -> Option<SpinButtonInput> {
        self.0.borrow_mut().push("input".to_owned());
        None
    }

    fn output(&self, _spin: &SpinButton, _query: &SpinButtonOutputQuery) -> SpinButtonOutput {
        self.0.borrow_mut().push("output".to_owned());
        SpinButtonOutput::Unhandled
    }

    fn value_changed(&self, _spin: &SpinButton, _source: &SpinButtonSnapshot) {
        self.0.borrow_mut().push("value_changed".to_owned());
    }

    fn wrapped(&self, _spin: &SpinButton, _source: &SpinButtonSnapshot) {
        self.0.borrow_mut().push("wrapped".to_owned());
    }

    fn change_value(
        &self,
        spin: &SpinButton,
        event: &SpinButtonChangeValue,
    ) -> Result<(), SpinButtonError> {
        let kind = scroll_type(event.action);
        self.0.borrow_mut().push(format!("change_value {kind}"));
        spin.change_value_default(event.action)
    }
}

type Trigger = fn(&SpinButton, &Rc<RefCell<Vec<String>>>);

fn triggers() -> Vec<(&'static str, Trigger)> {
    vec![
        ("set_value", |s, _| {
            let _ = s.set_value(5.0);
        }),
        ("set_value same", |s, _| {
            let _ = s.set_value(0.0);
        }),
        ("update", |s, log| {
            let _ = s.entry().set_text("12");
            log.borrow_mut().clear();
            let _ = s.update();
        }),
        ("change-value step", |s, _| {
            let _ = s.change_value(RangeAction::StepUp);
        }),
        ("change-value page", |s, _| {
            let _ = s.change_value(RangeAction::PageDown);
        }),
        ("spin wraps", |s, log| {
            let _ = s.set_value(UPPER);
            log.borrow_mut().clear();
            let _ = s.spin(SpinType::StepForward, 1.0);
        }),
        ("set_digits", |s, _| {
            let _ = s.set_digits(2);
        }),
    ]
}

#[test]
fn spin_button_class_handlers_run_for_their_calls_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("spin button vfuncs");
        for phase in PHASES {
            for (name, trigger) in triggers() {
                let log: Rc<RefCell<Vec<String>>> = Rc::default();
                let adjustment = Adjustment::new(0.0, 0.0, UPPER, 1.0, 10.0, 0.0).unwrap();
                let spin = SpinButton::new(Some(adjustment), 1.0, 0).unwrap();
                let _ = spin.set_class(Some(Rc::new(LoggingSpinClass(log.clone()))));
                let _ = spin.set_wrap(true);
                let _placed = scene.place(&OwnedWidget::new(spin.clone()), phase);
                log.borrow_mut().clear();
                trigger(&spin, &log);
                let calls = log.borrow().join(",");
                let text = spin
                    .entry()
                    .get_text()
                    .unwrap_or_else(|_| "error".to_owned());
                let got = format!("[{calls}]|{:.3} {text}", spin.value());
                let mut want = table.want(&format!("{}|{name}", phase.label()));
                if phase == Phase::Destroyed {
                    if let Some((_, row)) = DESTROYED_ROWS.iter().find(|(m, _)| *m == name) {
                        want = row;
                    }
                }
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}
