//! Module: hex_toolkit.tests.verify_gtk.r07.rangeb
//! Purpose: Sweep GtkRange and GtkScale against GTK 3.24 at their limits: the boolean, stepper
//! and value-position setters repeated and reverted (value and notifies) on a scale and a
//! scrollbar, the adjust_bounds, move_slider, value_changed and format_value class handlers for
//! out-of-range change-value, edge scroll types, equal and clamped writes and format digits, and
//! the new_with_range constructors (Scale, HScale, VScale) in every phase.
//! Created: 2026-11-28
//! Architecture: probes/rangeb.out (V/probes/gtk2-r07/rangeb.c, a ProbeScale subclass). Rust
//! RangeClass and ScaleClass objects log the same "vf:..." entries and chain to the defaults.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::range::{
    RangeAction, RangeClass, RangeError, RangeModel, RangeSensitivity, RangeSnapshot,
};
use hex_toolkit::scale::{Scale, ScaleClass, ScalePosition};
use hex_toolkit::scrollbar::Scrollbar;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/rangeb.out");
const KEY_FIELDS: usize = 2;
const BOOLEANS: [bool; 4] = [true, true, false, false];
const SCALE_BOOLEANS: [bool; 4] = [false, false, true, true];
const SENSITIVITIES: [RangeSensitivity; 4] = [
    RangeSensitivity::On,
    RangeSensitivity::On,
    RangeSensitivity::Off,
    RangeSensitivity::Auto,
];
const POSITIONS: [ScalePosition; 5] = [
    ScalePosition::Bottom,
    ScalePosition::Bottom,
    ScalePosition::Left,
    ScalePosition::Right,
    ScalePosition::Top,
];
/// Terminal destroy: a destroyed scale keeps its adjustment; GTK's disposed range drops it and
/// reads a fresh zero adjustment (as gtk-k08's adjustment lifecycle row).
const DESTROYED_KEEPS_ADJUSTMENT: &str = "the destroyed range keeps its adjustment";

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn push(&self, entry: impl Into<String>) {
        self.0.borrow_mut().push(entry.into());
    }

    fn take(&self) -> String {
        format!("[{}]", std::mem::take(&mut *self.0.borrow_mut()).join(","))
    }
}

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

fn sensitivity(value: RangeSensitivity) -> i32 {
    match value {
        RangeSensitivity::Auto => 0,
        RangeSensitivity::On => 1,
        RangeSensitivity::Off => 2,
    }
}

fn position(value: ScalePosition) -> i32 {
    match value {
        ScalePosition::Left => 0,
        ScalePosition::Right => 1,
        ScalePosition::Top => 2,
        ScalePosition::Bottom => 3,
    }
}

fn watch(widget: &WidgetState, log: &Log) {
    let sink = log.clone();
    let _ = widget.connect_notify(None, move |event| sink.push(format!("n:{}", event.name)));
}

fn range_setters(what: &str, r: &RangeModel, log: &Log, rows: &mut Vec<(String, String)>) {
    type Pair = (fn(&RangeModel, bool), fn(&RangeModel) -> bool);
    let pairs: [(&str, Pair); 4] = [
        (
            "set_flippable",
            (|r, v| r.set_flippable(v), RangeModel::get_flippable),
        ),
        (
            "set_show_fill_level",
            (
                |r, v| r.set_show_fill_level(v),
                RangeModel::get_show_fill_level,
            ),
        ),
        (
            "set_restrict_to_fill_level",
            (
                |r, v| {
                    let _ = r.set_restrict_to_fill_level(v);
                },
                RangeModel::get_restrict_to_fill_level,
            ),
        ),
        (
            "set_slider_size_fixed",
            (
                |r, v| r.set_slider_size_fixed(v),
                RangeModel::get_slider_size_fixed,
            ),
        ),
    ];
    for (name, (set, get)) in pairs {
        for (case, value) in BOOLEANS.into_iter().enumerate() {
            log.take();
            set(r, value);
            rows.push((
                format!("set|{what} {name} {case}"),
                format!("{}|{}", u8::from(get(r)), log.take()),
            ));
        }
    }
    for (case, value) in SENSITIVITIES.into_iter().enumerate() {
        log.take();
        r.set_lower_stepper_sensitivity(value);
        rows.push((
            format!("set|{what} set_lower_stepper_sensitivity {case}"),
            format!(
                "{}|{}",
                sensitivity(r.get_lower_stepper_sensitivity()),
                log.take()
            ),
        ));
        r.set_upper_stepper_sensitivity(value);
        rows.push((
            format!("set|{what} set_upper_stepper_sensitivity {case}"),
            format!(
                "{}|{}",
                sensitivity(r.get_upper_stepper_sensitivity()),
                log.take()
            ),
        ));
    }
}

fn adjustment() -> Adjustment {
    Adjustment::new(5.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap()
}

#[test]
fn range_and_scale_setters_repeat_and_revert_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut rows = Vec::new();
        let log = Log::default();
        let scale = Scale::new(BoxOrientation::Horizontal, Some(adjustment())).unwrap();
        let _ = scale.set_digits(0);
        watch(&scale.widget(), &log);
        range_setters("scale", &scale.range(), &log, &mut rows);
        type ScalePair = (fn(&Scale, bool), fn(&Scale) -> bool);
        let pairs: [(&str, ScalePair); 2] = [
            (
                "set_draw_value",
                (
                    |s, v| {
                        let _ = s.set_draw_value(v);
                    },
                    Scale::draw_value,
                ),
            ),
            (
                "set_has_origin",
                (|s, v| s.set_has_origin(v), Scale::has_origin),
            ),
        ];
        for (name, (set, get)) in pairs {
            for (case, value) in SCALE_BOOLEANS.into_iter().enumerate() {
                log.take();
                set(&scale, value);
                rows.push((
                    format!("set|scale {name} {case}"),
                    format!("{}|{}", u8::from(get(&scale)), log.take()),
                ));
            }
        }
        for (case, value) in POSITIONS.into_iter().enumerate() {
            log.take();
            scale.set_value_position(value);
            rows.push((
                format!("set|scale set_value_pos {case}"),
                format!("{}|{}", position(scale.value_position()), log.take()),
            ));
        }
        let _ = scale.set_draw_value(false);
        let offsets = scale.get_layout_offsets();
        rows.push((
            "set|scale get_layout_offsets no value".to_owned(),
            format!("{} {}|", offsets.x, offsets.y),
        ));
        let scrollbar = Scrollbar::new(BoxOrientation::Horizontal, Some(adjustment())).unwrap();
        let log = Log::default();
        watch(&scrollbar.widget(), &log);
        range_setters("scrollbar", &scrollbar.range(), &log, &mut rows);
        let mut sweep = Sweep::new("range and scale setters at their limits");
        for (key, got) in &rows {
            sweep.check(key, "set", got.as_str(), table.want(key));
        }
        let probe_rows = table
            .rows()
            .filter(|(key, _)| key.starts_with("set|"))
            .count();
        assert_eq!(rows.len(), probe_rows, "every probe setter row is swept");
        sweep.finish();
    });
}

/// The C ProbeScale's class handlers: adjust_bounds, move_slider (chained), value_changed.
struct RangeRecorder(Log);

impl RangeClass for RangeRecorder {
    fn adjust_bounds(&self, _range: &RangeModel, value: f64) {
        self.0.push(format!("vf:adjust_bounds:{value:.3}"));
    }

    fn move_slider(&self, range: &RangeModel, action: RangeAction) -> Result<(), RangeError> {
        self.0
            .push(format!("vf:move_slider:{}", scroll_type(action)));
        range.move_slider_default(action)
    }

    fn value_changed(&self, _range: &RangeModel, snapshot: &RangeSnapshot) {
        self.0
            .push(format!("vf:value_changed:{:.3}", snapshot.adjustment.value));
    }
}

struct ScaleRecorder;

impl ScaleClass for ScaleRecorder {}

fn probe_scale(log: &Log) -> Scale {
    let scale = Scale::new(BoxOrientation::Horizontal, Some(adjustment())).unwrap();
    let _ = scale.set_digits(0);
    scale
        .range()
        .set_class(Some(Rc::new(RangeRecorder(log.clone()))));
    scale.set_class(Some(Rc::new(ScaleRecorder)));
    scale
}

type Step = fn(&Scale, &Log);

fn vf_steps() -> Vec<(&'static str, Step)> {
    vec![
        ("change-value high", |s, _| {
            let _ = s.range().change_value(RangeAction::Jump, 1000.0);
        }),
        ("change-value low", |s, _| {
            let _ = s.range().change_value(RangeAction::Jump, -50.0);
        }),
        ("change-value over fill level", |s, log| {
            let _ = s.range().set_fill_level(30.0);
            let _ = s.range().set_restrict_to_fill_level(true);
            log.take();
            let _ = s.range().change_value(RangeAction::Jump, 80.0);
        }),
        ("move-slider none", |s, _| {
            let _ = s.range().move_slider(RangeAction::None);
        }),
        ("move-slider jump", |s, _| {
            let _ = s.range().move_slider(RangeAction::Jump);
        }),
        ("move-slider start", |s, _| {
            let _ = s.range().move_slider(RangeAction::Start);
        }),
        ("move-slider end", |s, _| {
            let _ = s.range().move_slider(RangeAction::End);
        }),
        ("move-slider end twice", |s, _| {
            let _ = s.range().move_slider(RangeAction::End);
            let _ = s.range().move_slider(RangeAction::End);
        }),
        ("move-slider step at start", |s, log| {
            let _ = s.range().set_value(0.0);
            log.take();
            let _ = s.range().move_slider(RangeAction::StepBackward);
        }),
        ("set_value same", |s, _| {
            let _ = s.range().set_value(5.0);
        }),
        ("set_value clamped", |s, _| {
            let _ = s.range().set_value(200.0);
            let _ = s.range().set_value(300.0);
        }),
    ]
}

#[test]
fn range_and_scale_class_handlers_take_edge_values_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("range and scale class handlers at their limits");
        for (name, step) in vf_steps() {
            let log = Log::default();
            let scale = probe_scale(&log);
            log.take();
            step(&scale, &log);
            let got = format!("{}|{:.3}", log.take(), scale.range().get_value());
            let key = format!("vf|{name}");
            sweep.check(name, "vf", got.as_str(), table.want(&key));
        }
        let log = Log::default();
        let scale = probe_scale(&log);
        let mut texts = Vec::new();
        for digits in [-1, 0, 2, 5] {
            let _ = scale.set_digits(digits);
            for value in [1.25, -0.4, 99.999] {
                texts.push(format!("{digits}:{}", scale.format_value(value)));
            }
        }
        let got = format!("[{}]|99.999", texts.join(" "));
        sweep.check(
            "format digits",
            "vf",
            got.as_str(),
            table.want("vf|format digits"),
        );
        sweep.finish();
    });
}

fn constructed(which: usize) -> Scale {
    match which {
        0 => Scale::with_range(BoxOrientation::Vertical, -5.0, 5.0, 0.25).unwrap(),
        1 => Scale::horizontal_with_range(0.0, 1.0, 0.1).unwrap(),
        _ => Scale::vertical_with_range(10.0, 1000.0, 7.0).unwrap(),
    }
}

#[test]
fn scale_range_constructors_keep_their_state_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("scale new_with_range lifecycle");
        for phase in Phase::ALL {
            for (which, name) in ["Scale", "HScale", "VScale"].into_iter().enumerate() {
                let scale = constructed(which);
                let before = scale.range().adjustment();
                let _placed = scene.place(&OwnedWidget::new(scale.clone()), phase);
                let a = scale.range().adjustment().snapshot();
                let got = format!(
                    "{:.3} {:.3} {:.3} {:.3} {:.3} {} {} {} {}",
                    a.value,
                    a.lower,
                    a.upper,
                    a.step_increment,
                    a.page_increment,
                    scale.digits(),
                    u8::from(scale.range().get_orientation() == BoxOrientation::Vertical),
                    u8::from(scale.draw_value()),
                    u8::from(scale.range().get_inverted())
                );
                let key = format!("ctor|{name} {}", phase.label());
                let want = if phase == Phase::Destroyed {
                    assert!(
                        scale.range().adjustment().same_owner(&before),
                        "{DESTROYED_KEEPS_ADJUSTMENT}"
                    );
                    let mapped = table.want(&format!("ctor|{name} mapped"));
                    let tail: Vec<&str> = table.want(&key).split(' ').skip(5).collect();
                    let head: Vec<&str> = mapped.split(' ').take(5).collect();
                    format!("{} {}", head.join(" "), tail.join(" "))
                } else {
                    table.want(&key).to_owned()
                };
                sweep.check(&key, "ctor", got, want);
            }
        }
        sweep.finish();
    });
}
