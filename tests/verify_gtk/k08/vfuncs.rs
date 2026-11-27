//! Module: hex_toolkit.tests.verify_gtk.k08.vfuncs
//! Purpose: Prove the virtual methods of Button, ToggleButton, Adjustment, Range, Scale,
//! Calendar, RadioButton, Switch, LinkButton and ScaleButton run in GTK 3.24's order relative
//! to ordinary handlers (run-first classes before them, run-last after), chain up to the
//! default, and stop with the destroyed widget.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/vfuncs.out (V/probes/gtk-k08/vfuncs.c): each override
//! logs "class:<signal>" and chains up (HexTk: through a unit struct with the trait defaults);
//! one handler logs "h:<signal>". A row logs one trigger when mapped and after destroy.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{KEY_FIELDS, Log};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::{Adjustment, AdjustmentClass};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::calendar::{
    Calendar, CalendarClass, CalendarDate, CalendarEventKind, CalendarKeyAction,
};
use hex_toolkit::link_button::{LinkButton, LinkButtonClass};
use hex_toolkit::radio_button::{RadioButton, RadioButtonClass, RadioGroupChange};
use hex_toolkit::range::{
    RangeAction, RangeClass, RangeError, RangeModel, RangeSnapshot, RangeValueRequest,
};
use hex_toolkit::scale::{Scale, ScaleClass};
use hex_toolkit::scale_button::{ScaleButton, ScaleButtonClass};
use hex_toolkit::switch::{Switch, SwitchClass, SwitchError};
use hex_toolkit::widget::{Button, ButtonAction, ButtonClass, ToggleButton, ToggleButtonClass};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/vfuncs.out");
/// Destroyed rows under terminal destroy: the destroyed widget refuses the trigger, so neither
/// its class nor a handler runs (GTK's disposed widget still runs the class closure).
const DESTROYED_ROWS: [&str; 15] = [
    "button clicked",
    "button pressed",
    "button released",
    "button enter",
    "button leave",
    "toggle toggled",
    "toggle clicked",
    "scale change-value",
    "scale move-slider",
    "calendar select_month",
    "calendar select_day",
    "radio group",
    "switch state-set",
    "link activate-link",
    "scale button value-changed",
];

struct ButtonDefaults;
impl ButtonClass for ButtonDefaults {}

struct LoggingButton(Log);
impl ButtonClass for LoggingButton {
    fn clicked(&self, button: &Button) {
        self.0.push("class:clicked");
        ButtonDefaults.clicked(button);
    }
    fn pressed(&self, button: &Button) {
        self.0.push("class:pressed");
        ButtonDefaults.pressed(button);
    }
    fn released(&self, button: &Button) {
        self.0.push("class:released");
        ButtonDefaults.released(button);
    }
    fn enter(&self, button: &Button) {
        self.0.push("class:enter");
        ButtonDefaults.enter(button);
    }
    fn leave(&self, button: &Button) {
        self.0.push("class:leave");
        ButtonDefaults.leave(button);
    }
}

struct LoggingToggle(Log);
impl ToggleButtonClass for LoggingToggle {
    fn toggled(&self, _toggle: &ToggleButton) {
        self.0.push("class:toggled");
    }
}

struct LoggingAdjustment(Log);
impl AdjustmentClass for LoggingAdjustment {
    fn changed(&self, _adjustment: &Adjustment) {
        self.0.push("class:changed");
    }
    fn value_changed(&self, _adjustment: &Adjustment) {
        self.0.push("class:value-changed");
    }
}

struct RangeDefaults;
impl RangeClass for RangeDefaults {}

struct LoggingRange(Log);
impl RangeClass for LoggingRange {
    fn adjust_bounds(&self, range: &RangeModel, value: f64) {
        self.0.push("class:adjust-bounds");
        RangeDefaults.adjust_bounds(range, value);
    }
    fn change_value(
        &self,
        range: &RangeModel,
        request: &RangeValueRequest,
    ) -> Result<bool, RangeError> {
        self.0.push("class:change-value");
        RangeDefaults.change_value(range, request)
    }
    fn move_slider(&self, range: &RangeModel, action: RangeAction) -> Result<(), RangeError> {
        self.0.push("class:move-slider");
        RangeDefaults.move_slider(range, action)
    }
    fn value_changed(&self, range: &RangeModel, snapshot: &RangeSnapshot) {
        self.0.push("class:value-changed");
        RangeDefaults.value_changed(range, snapshot);
    }
}

struct LoggingScale(Log);
impl ScaleClass for LoggingScale {
    fn format_value(&self, _scale: &Scale, value: f64) -> Option<String> {
        self.0.push("class:format-value");
        Some(format!("v{value:.0}"))
    }
}

struct LoggingCalendar(Log);
impl CalendarClass for LoggingCalendar {
    fn month_changed(&self, _calendar: &Calendar) {
        self.0.push("class:month-changed");
    }
    fn day_selected(&self, _calendar: &Calendar) {
        self.0.push("class:day-selected");
    }
    fn next_month(&self, _calendar: &Calendar) {
        self.0.push("class:next-month");
    }
    fn prev_year(&self, _calendar: &Calendar) {
        self.0.push("class:prev-year");
    }
}

struct LoggingRadio(Log);
impl RadioButtonClass for LoggingRadio {
    fn group_changed(&self, _radio: &RadioButton, _change: &RadioGroupChange) {
        self.0.push("class:group-changed");
    }
}

struct SwitchDefaults;
impl SwitchClass for SwitchDefaults {}

struct LoggingSwitch(Log);
impl SwitchClass for LoggingSwitch {
    fn state_set(&self, switch: &Switch, active: bool) -> Result<bool, SwitchError> {
        self.0.push("class:state-set");
        SwitchDefaults.state_set(switch, active)
    }
}

struct LoggingLink(Log);
impl LinkButtonClass for LoggingLink {
    fn activate_link(&self, _link: &LinkButton) -> bool {
        self.0.push("class:activate-link");
        true
    }
}

struct LoggingScaleButton(Log);
impl ScaleButtonClass for LoggingScaleButton {
    fn value_changed(&self, _button: &ScaleButton, _value: f64) {
        self.0.push("class:value-changed");
    }
}

/// One subject: its toplevel child, its widget and the trigger of the row.
struct Case {
    owned: OwnedWidget,
    trigger: Box<dyn Fn()>,
}

fn hook(log: &Log, name: &'static str) -> impl Fn() + 'static {
    let log = log.clone();
    move || log.push(name)
}

fn button_case(log: &Log, action: Option<ButtonAction>) -> Case {
    let button = Button::new("Go");
    button
        .set_class(Some(Rc::new(LoggingButton(log.clone()))))
        .unwrap();
    let h = hook(log, "h:clicked");
    button.connect_clicked(move |_| h()).unwrap();
    for (kind, name) in [
        (ButtonAction::Pressed, "h:pressed"),
        (ButtonAction::Released, "h:released"),
        (ButtonAction::Enter, "h:enter"),
        (ButtonAction::Leave, "h:leave"),
    ] {
        let h = hook(log, name);
        button.connect_action(kind, move |_| h()).unwrap();
    }
    let target = button.clone();
    Case {
        owned: OwnedWidget::new(button),
        trigger: Box::new(move || {
            let _ = match action {
                Some(action) => target.emit_action(action),
                None => target.clicked(),
            };
        }),
    }
}

fn toggle_case(log: &Log, click: bool) -> Case {
    let toggle = ToggleButton::new("Go");
    toggle
        .set_class(Some(Rc::new(LoggingToggle(log.clone()))))
        .unwrap();
    let h = hook(log, "h:toggled");
    toggle.connect_toggled(move |_| h()).unwrap();
    let h = hook(log, "h:clicked");
    toggle.connect_clicked(move |_| h()).unwrap();
    let target = toggle.clone();
    Case {
        owned: OwnedWidget::new(toggle),
        trigger: Box::new(move || {
            let _ = if click {
                target.button().clicked()
            } else {
                target.toggled()
            };
        }),
    }
}

fn scale_case(log: &Log, kind: &'static str) -> Case {
    let adjustment = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap();
    let scale = Scale::new(BoxOrientation::Horizontal, Some(adjustment)).unwrap();
    let _ = scale.set_digits(0);
    let range = scale.range();
    range.set_class(Some(Rc::new(LoggingRange(log.clone()))));
    scale.set_class(Some(Rc::new(LoggingScale(log.clone()))));
    let h = hook(log, "h:value-changed");
    range.connect_value_changed(move |_| h());
    let h = hook(log, "h:adjust-bounds");
    range.connect_adjust_bounds(move |_| h());
    let h = hook(log, "h:move-slider");
    range.connect_move_slider(move |_| h());
    let h = hook(log, "h:change-value");
    range.connect_change_value(move |_| {
        h();
        false
    });
    let h = hook(log, "h:format-value");
    scale.connect_format_value(move |_| {
        h();
        None
    });
    let (target, step, log) = (scale.clone(), Rc::new(Cell::new(10.0)), log.clone());
    Case {
        owned: OwnedWidget::new(scale),
        trigger: Box::new(move || {
            let range = target.range();
            step.set(step.get() + 1.0);
            let _ = match kind {
                "set_value" => range.set_value(step.get()),
                "change-value" => range.change_value(RangeAction::Jump, step.get()),
                "move-slider" => range.move_slider(RangeAction::StepForward),
                _ => {
                    let text = target.emit_format_value(4.0);
                    log.push(text.as_deref().unwrap_or("null"));
                    Ok(())
                }
            };
        }),
    }
}

fn calendar_case(log: &Log, kind: &'static str) -> Case {
    let date = CalendarDate {
        year: 2024,
        month: 5,
        day: 15,
    };
    let calendar = Calendar::with_date(date, 0).unwrap();
    calendar.set_class(Some(Rc::new(LoggingCalendar(log.clone()))));
    let sink = log.clone();
    calendar.connect_event(move |event| {
        let name = match event.kind {
            CalendarEventKind::MonthChanged => "h:month-changed",
            CalendarEventKind::DaySelected => "h:day-selected",
            CalendarEventKind::NextMonth => "h:next-month",
            CalendarEventKind::PreviousYear => "h:prev-year",
            _ => return,
        };
        sink.push(name);
    });
    let target = calendar.clone();
    let ltr = WidgetLayoutDirection::LeftToRight;
    Case {
        owned: OwnedWidget::new(calendar),
        trigger: Box::new(move || {
            let _ = match kind {
                "select_month" => target.select_month(3, 2024),
                "select_day" => target.select_day(4),
                "next month" => target
                    .key_action(CalendarKeyAction::Right, true, ltr)
                    .map(drop),
                _ => target
                    .key_action(CalendarKeyAction::Up, true, ltr)
                    .map(drop),
            };
        }),
    }
}

fn radio_case(log: &Log, other: &RadioButton) -> Case {
    let radio = RadioButton::new_with_label(None, "Go").unwrap();
    radio.set_class(Some(Rc::new(LoggingRadio(log.clone()))));
    let h = hook(log, "h:group-changed");
    radio.connect_group_changed(move |_| h());
    let (target, other) = (radio.clone(), other.clone());
    Case {
        owned: OwnedWidget::new(radio),
        trigger: Box::new(move || {
            let _ = if target.members().map_or(0, |m| m.len()) > 1 {
                target.join_group(None)
            } else {
                target.join_group(Some(&other))
            };
        }),
    }
}

fn switch_case(log: &Log) -> Case {
    let switch = Switch::new();
    switch.set_class(Some(Rc::new(LoggingSwitch(log.clone()))));
    let h = hook(log, "h:state-set");
    switch.on_state_set(move |_| {
        h();
        false
    });
    let target = switch.clone();
    Case {
        owned: OwnedWidget::new(switch),
        trigger: Box::new(move || {
            let _ = target.set_active(!target.is_active());
        }),
    }
}

fn link_case(log: &Log) -> Case {
    let class = Rc::new(LoggingLink(log.clone()));
    let link = LinkButton::with_class("https://example.invalid/a", Some("Go"), class).unwrap();
    let h = hook(log, "h:activate-link");
    link.connect_activate_link(move |_| {
        h();
        false
    });
    let target = link.clone();
    Case {
        owned: OwnedWidget::new(link.button().clone()),
        trigger: Box::new(move || {
            let _ = target.button().clicked();
        }),
    }
}

fn scale_button_case(log: &Log) -> Case {
    let adjustment = Adjustment::new(0.0, 0.0, 100.0, 2.0, 20.0, 0.0).unwrap();
    let class = Rc::new(LoggingScaleButton(log.clone()));
    let button = ScaleButton::with_class(4, adjustment, &[], None, class).unwrap();
    let h = hook(log, "h:value-changed");
    button.connect_value_changed(move |_| h());
    let (target, step) = (button.clone(), Rc::new(Cell::new(10.0)));
    Case {
        owned: OwnedWidget::new(button.button()),
        trigger: Box::new(move || {
            step.set(step.get() + 1.0);
            let _ = target.set_value(step.get());
        }),
    }
}

fn make(name: &str, log: &Log, other: &RadioButton) -> Case {
    match name {
        "button clicked" => button_case(log, None),
        "button pressed" => button_case(log, Some(ButtonAction::Pressed)),
        "button released" => button_case(log, Some(ButtonAction::Released)),
        "button enter" => button_case(log, Some(ButtonAction::Enter)),
        "button leave" => button_case(log, Some(ButtonAction::Leave)),
        "toggle toggled" => toggle_case(log, false),
        "toggle clicked" => toggle_case(log, true),
        "scale set_value" => scale_case(log, "set_value"),
        "scale change-value" => scale_case(log, "change-value"),
        "scale move-slider" => scale_case(log, "move-slider"),
        "scale format-value" => scale_case(log, "format-value"),
        "calendar select_month" => calendar_case(log, "select_month"),
        "calendar select_day" => calendar_case(log, "select_day"),
        "calendar next month" => calendar_case(log, "next month"),
        "calendar prev year" => calendar_case(log, "prev year"),
        "radio group" => radio_case(log, other),
        "switch state-set" => switch_case(log),
        "link activate-link" => link_case(log),
        _ => scale_button_case(log),
    }
}

const CASES: [&str; 19] = [
    "button clicked",
    "button pressed",
    "button released",
    "button enter",
    "button leave",
    "toggle toggled",
    "toggle clicked",
    "scale set_value",
    "scale change-value",
    "scale move-slider",
    "scale format-value",
    "calendar select_month",
    "calendar select_day",
    "calendar next month",
    "calendar prev year",
    "radio group",
    "switch state-set",
    "link activate-link",
    "scale button value-changed",
];

fn sweep_cases(title: &'static str, prefixes: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let other = RadioButton::new_with_label(None, "O").unwrap();
        let mut sweep = Sweep::new(title);
        for name in CASES
            .into_iter()
            .filter(|name| prefixes.iter().any(|p| name.starts_with(p)))
        {
            let log = Log::default();
            let case = make(name, &log, &other);
            let _placed = scene.place(&case.owned, Phase::Mapped);
            log.take();
            (case.trigger)();
            let key = format!("vfunc|{name} live");
            sweep.check(&key, "live", log.take().as_str(), table.want(&key));
            case.owned.widget_state().destroy();
            log.take();
            (case.trigger)();
            let key = format!("vfunc|{name} destroyed");
            let want = if DESTROYED_ROWS.contains(&name) {
                "[]"
            } else {
                table.want(&key)
            };
            sweep.check(&key, "destroyed", log.take().as_str(), want);
        }
        sweep.finish();
    });
}

#[test]
fn button_and_toggle_vfuncs_run_first_and_stop_with_the_widget() {
    sweep_cases("button vfuncs", &["button", "toggle"]);
}

#[test]
fn range_and_scale_vfuncs_run_last_and_chain_to_the_defaults() {
    sweep_cases("range vfuncs", &["scale "]);
}

#[test]
fn calendar_radio_switch_link_and_scale_button_vfuncs_follow_gtk_order() {
    sweep_cases(
        "control vfuncs",
        &["calendar", "radio", "switch", "link", "scale button"],
    );
}

#[test]
fn adjustment_vfuncs_run_first_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("adjustment vfuncs");
        let log = Log::default();
        let a = Adjustment::new(0.0, 0.0, 100.0, 0.0, 0.0, 0.0).unwrap();
        a.set_class(Some(Rc::new(LoggingAdjustment(log.clone()))));
        let h = hook(&log, "h:changed");
        a.connect_changed(move |_| h());
        let h = hook(&log, "h:value-changed");
        a.connect_value_changed(move |_| h());
        let _ = a.set_value(50.0);
        let key = "vfunc|adjustment set_value live";
        sweep.check(key, "live", log.take().as_str(), table.want(key));
        let _ = a.set_upper(90.0);
        let key = "vfunc|adjustment set_upper live";
        sweep.check(key, "live", log.take().as_str(), table.want(key));
        let _ = a.configure(10.0, 0.0, 50.0, 1.0, 5.0, 0.0);
        let key = "vfunc|adjustment configure live";
        sweep.check(key, "live", log.take().as_str(), table.want(key));
        sweep.finish();
    });
}
