//! Module: hex_toolkit.tests.verify_gtk.r07.controls
//! Purpose: Sweep simple controls against GTK 3.24: no-argument constructors' defaults, LevelBar
//! new_for_interval in every phase, LevelBar inverted/mode and offset-changed (the signal whose
//! class closure is offset_changed) for edge offsets, ProgressBar ellipsize, inverted and
//! show-text repeated, and Arrow.set over every type.
//! Created: 2026-11-28
//! Architecture: probes/controls2.out (V/probes/gtk2-r07/controls2.c). HexTk's LevelBar has no
//! class hook, so the probe's "vf:offset-changed" entries (the class closure, which runs first)
//! are compared through the offset-changed emission that GTK documents as invoking it.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::level_bar::{LevelBar, LevelBarMode};
use hex_toolkit::misc::{Arrow, ArrowType};
use hex_toolkit::progress_bar::{ProgressBar, ProgressBarEllipsize};
use hex_toolkit::spinner::Spinner;
use hex_toolkit::switch::Switch;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/controls2.out");
const KEY_FIELDS: usize = 2;
const LOW: &str = "low";
const HIGH: &str = "high";
const FULL: &str = "full";
/// The probe's class-closure entry: in HexTk the emission itself stands for it.
const CLASS_ENTRY: &str = "vf:offset-changed:";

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

fn watch(widget: &WidgetState, log: &Log) {
    let sink = log.clone();
    let _ = widget.connect_notify(None, move |event| sink.push(format!("n:{}", event.name)));
}

fn offset(bar: &LevelBar, name: &str) -> String {
    match bar.get_offset_value(Some(name)) {
        Some(value) => format!("1:{value:.3}"),
        None => "0:-1.000".to_owned(),
    }
}

fn lstate(bar: &LevelBar) -> String {
    let mode = u8::from(bar.mode() == LevelBarMode::Discrete);
    format!(
        "{:.3} {:.3} {:.3} m={mode} i={} low={} high={} full={}",
        bar.value(),
        bar.min_value(),
        bar.max_value(),
        u8::from(bar.inverted()),
        offset(bar, LOW),
        offset(bar, HIGH),
        offset(bar, FULL)
    )
}

fn ellipsize(value: ProgressBarEllipsize) -> i32 {
    match value {
        ProgressBarEllipsize::None => 0,
        ProgressBarEllipsize::Start => 1,
        ProgressBarEllipsize::Middle => 2,
        ProgressBarEllipsize::End => 3,
    }
}

fn pstate(p: &ProgressBar) -> String {
    format!(
        "{:.3} {:.3} {} st={} e={} i={}",
        p.fraction(),
        p.pulse_step(),
        p.text()
            .map_or_else(|| "null".to_owned(), |text| text.to_string()),
        u8::from(p.show_text()),
        ellipsize(p.ellipsize()),
        u8::from(p.inverted())
    )
}

/// The GTK row with its class-closure entries removed, for the emission-only HexTk log.
fn without_class_entries(row: &str) -> String {
    let (log, rest) = row.split_once('|').unwrap_or((row, ""));
    let entries: Vec<&str> = log
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .filter(|entry| !entry.is_empty() && !entry.starts_with(CLASS_ENTRY))
        .collect();
    format!("[{}]|{rest}", entries.join(","))
}

#[test]
fn simple_control_constructors_answer_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("simple control constructors");
        let bar = LevelBar::new();
        let got = format!("{} o=0", lstate(&bar));
        sweep.check("LevelBar", "new", got.as_str(), table.want("new|LevelBar"));
        let p = ProgressBar::new();
        let got = format!("{} o=0", pstate(&p));
        sweep.check(
            "ProgressBar",
            "new",
            got.as_str(),
            table.want("new|ProgressBar"),
        );
        let spinner = Spinner::new();
        let got = format!(
            "active={} visible={}",
            u8::from(spinner.active_property()),
            u8::from(spinner.widget().is_visible())
        );
        sweep.check("Spinner", "new", got.as_str(), table.want("new|Spinner"));
        let switch = Switch::new();
        let got = format!(
            "active={} state={}",
            u8::from(switch.is_active()),
            u8::from(switch.state())
        );
        sweep.check("Switch", "new", got.as_str(), table.want("new|Switch"));
        let (a, b) = (LevelBar::new(), LevelBar::new());
        let _ = a.set_value(0.5);
        sweep.check(
            "LevelBar",
            "independent",
            lstate(&b).as_str(),
            table.want("new|LevelBar independent"),
        );
        for phase in Phase::ALL {
            let bar = LevelBar::new_for_interval(2.0, 8.0).unwrap();
            let _placed = scene.place(&OwnedWidget::new(bar.clone()), phase);
            let key = format!("ctor|LevelBar new_for_interval {}", phase.label());
            sweep.check(&key, "ctor", lstate(&bar).as_str(), table.want(&key));
        }
        sweep.finish();
    });
}

#[test]
fn level_and_progress_bars_and_arrows_follow_gtk_at_their_limits() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("level bar, progress bar and arrow at their limits");
        let mut row = |key: &str, got: String, want: String| {
            sweep.check(key, "row", got, want);
        };
        let log = Log::default();
        let l = LevelBar::new();
        watch(&l.widget(), &log);
        let sink = log.clone();
        l.connect_offset_changed(move |change| {
            sink.push(format!(
                "offset-changed:{}",
                change.name.as_deref().unwrap_or("")
            ));
        });
        log.take();
        let want = |key: &str| without_class_entries(table.want(key));
        for (case, value) in [true, true, false, false].into_iter().enumerate() {
            let _ = l.set_inverted(value);
            let key = format!("level|set_inverted {case}");
            row(&key, format!("{}|{}", log.take(), lstate(&l)), want(&key));
        }
        use LevelBarMode as M;
        for (case, value) in [M::Discrete, M::Discrete, M::Continuous, M::Continuous]
            .into_iter()
            .enumerate()
        {
            let _ = l.set_mode(value);
            let key = format!("level|set_mode {case}");
            row(&key, format!("{}|{}", log.take(), lstate(&l)), want(&key));
        }
        let _ = l.set_max_value(5.0);
        log.take();
        let _ = l.set_mode(M::Discrete);
        let _ = l.set_value(2.6);
        let key = "level|discrete fractional value";
        row(key, format!("{}|{}", log.take(), lstate(&l)), want(key));
        let _ = l.set_mode(M::Continuous);
        log.take();
        let steps: [(&str, Option<&str>, Option<f64>); 10] = [
            ("add full", Some(FULL), Some(0.5)),
            ("add full same", Some(FULL), Some(0.5)),
            ("add full moved", Some(FULL), Some(4.0)),
            ("add above max", Some(FULL), Some(9.0)),
            ("add below min", Some(FULL), Some(-1.0)),
            ("move low to min", Some(LOW), Some(0.0)),
            ("remove missing", Some("missing"), None),
            ("remove full", Some(FULL), None),
            ("remove null", None, None),
            ("max below offsets", None, Some(1.0)),
        ];
        for (case, name, value) in steps {
            let _ = match (case, value) {
                ("max below offsets", Some(value)) => l.set_max_value(value),
                (_, Some(value)) => l.add_offset_value(name, value),
                (_, None) => l.remove_offset_value(name),
            };
            let key = format!("level|{case}");
            row(&key, format!("{}|{}", log.take(), lstate(&l)), want(&key));
        }
        let log = Log::default();
        let p = ProgressBar::new();
        watch(&p.widget(), &log);
        log.take();
        use ProgressBarEllipsize as E;
        for (case, value) in [E::End, E::End, E::Start, E::Middle, E::None, E::None]
            .into_iter()
            .enumerate()
        {
            let _ = p.set_ellipsize(value);
            let key = format!("progress|set_ellipsize {case}");
            row(
                &key,
                format!("{}|{}", log.take(), pstate(&p)),
                table.want(&key).to_owned(),
            );
        }
        for (case, value) in [true, true, false, false].into_iter().enumerate() {
            let _ = p.set_inverted(value);
            let key = format!("progress|set_inverted {case}");
            row(
                &key,
                format!("{}|{}", log.take(), pstate(&p)),
                table.want(&key).to_owned(),
            );
        }
        for (case, value) in [true, true, false, false].into_iter().enumerate() {
            let _ = p.set_show_text(value);
            let key = format!("progress|set_show_text {case}");
            row(
                &key,
                format!("{}|{}", log.take(), pstate(&p)),
                table.want(&key).to_owned(),
            );
        }
        let _ = p.set_text(Some(""));
        log.take();
        let _ = p.set_show_text(true);
        let key = "progress|show empty text";
        row(
            key,
            format!("{}|{}", log.take(), pstate(&p)),
            table.want(key).to_owned(),
        );
        let log = Log::default();
        let arrow = Arrow::new(ArrowType::Right, FrameShadowType::Out);
        watch(&arrow.widget(), &log);
        log.take();
        let arrow_number = |t: ArrowType| match t {
            ArrowType::Up => 0,
            ArrowType::Down => 1,
            ArrowType::Left => 2,
            ArrowType::Right => 3,
            ArrowType::None => 4,
        };
        let shadow_number = |s: FrameShadowType| match s {
            FrameShadowType::None => 0,
            FrameShadowType::In => 1,
            FrameShadowType::Out => 2,
            FrameShadowType::EtchedIn => 3,
            FrameShadowType::EtchedOut => 4,
        };
        let sets = [
            (ArrowType::Right, FrameShadowType::Out),
            (ArrowType::Up, FrameShadowType::Out),
            (ArrowType::Up, FrameShadowType::In),
            (ArrowType::None, FrameShadowType::None),
            (ArrowType::Down, FrameShadowType::EtchedOut),
        ];
        for (case, (kind, shadow)) in sets.into_iter().enumerate() {
            arrow.set(kind, shadow);
            let got = format!(
                "{}|{} {}",
                log.take(),
                arrow_number(arrow.arrow_type()),
                shadow_number(arrow.shadow_type())
            );
            let key = format!("arrow|set {case}");
            row(&key, got, table.want(&key).to_owned());
        }
        sweep.finish();
    });
}
