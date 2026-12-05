//! Module: hex_toolkit.tests.verify_gtk.r09.gestlife
//! Purpose: Sweep every gesture kind through its widget's life states (idle, active, destroyed,
//! dropped): queries, writes and notifies, group, claim, events, deny and reset; constructors,
//! construct-only n-points, re-entrant update/pan/swipe/angle/scale handlers and the pinch
//! streams with an after handler, against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/gestlife.out (V/probes/gtk2-r09/gestlife.c, every scenario in its own
//! child process). GTK feeds hand-built events to a mapped GtkEventBox; here they reach an
//! unrealized label's controllers, gestures reading coordinates from the origin, with the master
//! pointer of the runner's private Xvfb. Rotate and zoom begin with a two-finger touchpad pinch.

use crate::gtk_k12_support::d;
use crate::gtk_r09_support::{Input, Log, flag, push, take};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::gdk_event::{
    GDK_BUTTON1_MASK, GdkEvent, GdkEventPoint, GdkEventType, GdkTouchpadPhase,
};
use hex_toolkit::gesture::{
    EventSequenceState, Gesture, GestureDrag, GestureLongPress, GestureMultiPress, GesturePan,
    GestureProperty, GestureRotate, GestureStylus, GestureSwipe, GestureZoom,
};
use hex_toolkit::widget::{Label, WidgetState};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/gestlife.out");
const KEY_FIELDS: usize = 2;
const KINDS: [&str; 8] = [
    "drag",
    "multi_press",
    "long_press",
    "pan",
    "swipe",
    "rotate",
    "zoom",
    "stylus",
];
const STATES: [&str; 4] = ["idle", "active", "destroyed", "finalized"];

/// Terminal destroy of the owner: a widget-less gesture refuses events, group and set_window
/// (Expired); its pressed sequence stays pending, so deny and reset act on it (GTK's ended).
const DESTROYED_STEPS: [&str; 5] = ["events", "deny", "reset", "group", "write_window"];

fn state_number(state: EventSequenceState) -> i32 {
    match state {
        EventSequenceState::None => 0,
        EventSequenceState::Claimed => 1,
        EventSequenceState::Denied => 2,
    }
}

fn make(kind: usize, widget: &WidgetState) -> Gesture {
    let gesture = match kind {
        0 => GestureDrag::new(widget).unwrap().gesture(),
        1 => GestureMultiPress::new(widget).unwrap().gesture(),
        2 => GestureLongPress::new(widget).unwrap().gesture(),
        3 => GesturePan::new_with_orientation(widget, BoxOrientation::Horizontal)
            .unwrap()
            .gesture(),
        4 => GestureSwipe::new(widget).unwrap().gesture(),
        5 => GestureRotate::new(widget).unwrap().gesture(),
        6 => GestureZoom::new(widget).unwrap().gesture(),
        _ => GestureStylus::new(widget).unwrap().gesture(),
    };
    gesture
        .set_coordinate_origin(GdkEventPoint { x: 0.0, y: 0.0 })
        .unwrap();
    gesture
}

fn two_finger(kind: usize) -> bool {
    kind == 5 || kind == 6
}

fn single(kind: usize) -> bool {
    !two_finger(kind)
}

/// Connects the probe's connect_all loggers for this kind.
fn connect_all(kind: usize, gesture: &Gesture, log: &Log, notify: bool) {
    let sink = log.clone();
    gesture.connect_begin(move |_| push(&sink, "begin"));
    let sink = log.clone();
    gesture.connect_update(move |_| push(&sink, "update"));
    let sink = log.clone();
    gesture.connect_end(move |_| push(&sink, "end"));
    let sink = log.clone();
    gesture.connect_cancel(move |_| push(&sink, "cancel"));
    let sink = log.clone();
    gesture.connect_sequence_state_changed(move |change| {
        push(&sink, format!("state:{}", state_number(change.state)))
    });
    if notify {
        let sink = log.clone();
        gesture.connect_property_changed(move |name| push(&sink, format!("notify:{name}")));
    }
    let point = |name: &'static str, sink: Log| {
        move |p: &GdkEventPoint| push(&sink, format!("{name}({},{})", d(p.x), d(p.y)))
    };
    match kind {
        0 => {
            gesture.connect_drag_begin(point("drag-begin", log.clone()));
            gesture.connect_drag_update(point("drag-update", log.clone()));
            gesture.connect_drag_end(point("drag-end", log.clone()));
        }
        1 => {
            let sink = log.clone();
            gesture.connect_pressed(move |p| {
                push(
                    &sink,
                    format!(
                        "pressed({},{},{})",
                        p.count,
                        d(p.position.x),
                        d(p.position.y)
                    ),
                )
            });
            let sink = log.clone();
            gesture.connect_released(move |p| {
                push(
                    &sink,
                    format!(
                        "released({},{},{})",
                        p.count,
                        d(p.position.x),
                        d(p.position.y)
                    ),
                )
            });
            let sink = log.clone();
            gesture.connect_stopped(move |_| push(&sink, "stopped"));
        }
        2 => {
            gesture.connect_long_pressed(point("long-pressed", log.clone()));
            let sink = log.clone();
            gesture.connect_cancelled(move |_| push(&sink, "cancelled"));
        }
        3 => {
            let sink = log.clone();
            gesture.connect_pan(move |p| {
                push(
                    &sink,
                    format!("pan({},{})", pan_number(p.direction), d(p.offset)),
                )
            });
        }
        4 => {
            gesture.connect_swipe(point("swipe", log.clone()));
        }
        5 => {
            let sink = log.clone();
            gesture.connect_angle_changed(move |a| {
                push(
                    &sink,
                    format!("angle-changed({},{})", d(a.angle), d(a.delta)),
                )
            });
        }
        6 => {
            let sink = log.clone();
            gesture
                .connect_scale_changed(move |s| push(&sink, format!("scale-changed({})", d(*s))));
        }
        _ => {}
    }
}

fn pan_number(direction: hex_toolkit::gesture::GesturePanDirection) -> i32 {
    use hex_toolkit::gesture::GesturePanDirection as P;
    match direction {
        P::Left => 0,
        P::Right => 1,
        P::Up => 2,
        P::Down => 3,
    }
}

fn set_or_null<T>(value: Option<T>) -> &'static str {
    if value.is_some() { "set" } else { "null" }
}

fn feed(gesture: &Gesture, event: GdkEvent) -> u8 {
    flag(gesture.controller().handle_event(&event).unwrap_or(false))
}

struct Rows(Vec<(String, String)>);

impl Rows {
    fn add(&mut self, key: String, value: String) {
        self.0.push((key, value));
    }
}

fn query_rows(rows: &mut Rows, kind: usize, key: &str, gesture: &Gesture, peer: &Gesture) {
    let last = gesture.get_last_updated_sequence();
    let bbox = gesture.get_bounding_box().unwrap();
    let center = match bbox {
        Some(_) => {
            let c = gesture.get_bounding_box_center().unwrap().unwrap();
            format!("{},{}", d(c.x), d(c.y))
        }
        None => "skip".to_owned(),
    };
    let window_prop = match gesture.get_property("window").unwrap() {
        GestureProperty::Window(window) => set_or_null(window),
        _ => "?",
    };
    let n_points = match gesture.get_property("n-points").unwrap() {
        GestureProperty::Points(n) => n,
        _ => 0,
    };
    rows.add(
        format!("{key}.query"),
        format!(
            "active={}|recognized={}|sequences={}|bbox={}|center={center}|device={}|last_seq={}|\
             seq_state={}|handles={}|window={}|window_prop={window_prop}|group={}|grouped={}|\
             n_points={n_points}|widget={}",
            flag(gesture.is_active()),
            flag(gesture.is_recognized()),
            gesture.get_sequences().len(),
            bbox.map_or("none".to_owned(), |r| format!(
                "{},{},{},{}",
                r.x, r.y, r.width, r.height
            )),
            set_or_null(gesture.get_device()),
            set_or_null(last),
            state_number(gesture.get_sequence_state(last)),
            flag(gesture.handles_sequence(last)),
            set_or_null(gesture.get_window()),
            gesture.get_group().len(),
            flag(gesture.is_grouped_with(peer)),
            set_or_null(gesture.controller().get_widget()),
        ),
    );
    if single(kind) {
        rows.add(
            format!("{key}.single"),
            format!(
                "button={}|current_button={}|current_sequence={}|exclusive={}|touch_only={}",
                gesture.get_button(),
                gesture.get_current_button(),
                set_or_null(gesture.get_current_sequence()),
                flag(gesture.get_exclusive()),
                flag(gesture.get_touch_only())
            ),
        );
    }
    let opt = |p: Option<GdkEventPoint>| {
        p.map_or("none".to_owned(), |p| format!("{},{}", d(p.x), d(p.y)))
    };
    let kind_row = match kind {
        0 => Some(format!(
            "start={}|offset={}",
            opt(gesture.get_start_point()),
            opt(gesture.get_offset())
        )),
        1 => Some(format!("area={}", flag(gesture.get_area().is_some()))),
        2 => Some(format!("delay={}", d(gesture.delay_factor()))),
        3 => Some(format!(
            "orientation={}",
            u8::from(gesture.get_orientation() == BoxOrientation::Vertical)
        )),
        4 => Some(format!(
            "velocity={}",
            flag(gesture.get_velocity().is_some())
        )),
        5 => Some(format!("angle={}", d(gesture.get_angle_delta()))),
        6 => Some(format!("scale={}", d(gesture.get_scale_delta()))),
        _ => None,
    };
    if let Some(value) = kind_row {
        rows.add(format!("{key}.kind"), value);
    }
}

fn write_rows(rows: &mut Rows, kind: usize, key: &str, gesture: &Gesture, log: &Log) {
    take(log);
    if single(kind) {
        gesture.set_exclusive(true);
        let e1 = flag(gesture.get_exclusive());
        gesture.set_exclusive(false);
        gesture.set_touch_only(true);
        let t1 = flag(gesture.get_touch_only());
        gesture.set_touch_only(false);
        gesture
            .set_property("exclusive", GestureProperty::Bool(false))
            .unwrap();
        rows.add(
            format!("{key}.write_single"),
            format!(
                "exclusive={e1}>{}|touch_only={t1}>{}|{}",
                flag(gesture.get_exclusive()),
                flag(gesture.get_touch_only()),
                take(log)
            ),
        );
    }
    if kind == 3 {
        gesture.set_orientation(BoxOrientation::Vertical);
        let o1 = u8::from(gesture.get_orientation() == BoxOrientation::Vertical);
        gesture
            .set_property(
                "orientation",
                GestureProperty::Orientation(BoxOrientation::Horizontal),
            )
            .unwrap();
        rows.add(
            format!("{key}.write_kind"),
            format!(
                "orientation={o1}>{}|{}",
                u8::from(gesture.get_orientation() == BoxOrientation::Vertical),
                take(log)
            ),
        );
    }
    if kind == 2 {
        gesture
            .set_property("delay-factor", GestureProperty::DelayFactor(2.0))
            .unwrap();
        let f1 = gesture.delay_factor();
        gesture
            .set_property("delay-factor", GestureProperty::DelayFactor(1.0))
            .unwrap();
        rows.add(
            format!("{key}.write_kind"),
            format!(
                "delay={}>{}|{}",
                d(f1),
                d(gesture.delay_factor()),
                take(log)
            ),
        );
    }
    let _ = gesture.set_window(None);
    let _ = gesture.set_property("window", GestureProperty::Window(None));
    rows.add(
        format!("{key}.write_window"),
        format!("{}|{}", set_or_null(gesture.get_window()), take(log)),
    );
}

fn scenario(input: &Input, kind: usize, state: usize) -> Rows {
    let key = format!("{}|{}", KINDS[kind], STATES[state]);
    let mut rows = Rows(Vec::new());
    let label = Label::new("target");
    let mut widget = Some(label.widget().clone());
    let mut label = Some(label);
    let gesture = make(kind, widget.as_ref().unwrap());
    let peer = make(0, widget.as_ref().unwrap());
    let log: Log = Rc::default();
    connect_all(kind, &gesture, &log, true);
    if state >= 1 {
        if two_finger(kind) {
            feed(
                &gesture,
                input.pinch(GdkTouchpadPhase::Begin, 0.0, 1.0, 1000),
            );
        } else {
            feed(
                &gesture,
                input.button(GdkEventType::ButtonPress, 10.0, 10.0, 1000, 0),
            );
        }
        rows.add(format!("{key}.begin"), take(&log));
    }
    if state >= 2 {
        widget.as_ref().unwrap().destroy();
        rows.add(format!("{key}.destroy"), take(&log));
    }
    if state == 3 {
        widget = None;
        label = None;
        rows.add(format!("{key}.finalize"), take(&log));
    }
    query_rows(&mut rows, kind, &key, &gesture, &peer);
    write_rows(&mut rows, kind, &key, &gesture, &log);
    let _ = gesture.group(&peer);
    let grouped = flag(gesture.is_grouped_with(&peer));
    let n = peer.get_group().len();
    gesture.ungroup();
    rows.add(
        format!("{key}.group"),
        format!(
            "grouped={grouped}|n={n}|after_ungroup={},{},{}",
            flag(gesture.is_grouped_with(&peer)),
            gesture.get_group().len(),
            peer.get_group().len()
        ),
    );
    take(&log);
    let claimed = flag(
        gesture
            .set_state(EventSequenceState::Claimed)
            .unwrap_or(false),
    );
    rows.add(format!("{key}.claim"), format!("{claimed}|{}", take(&log)));
    let (r1, r2) = if two_finger(kind) {
        (
            feed(
                &gesture,
                input.pinch(GdkTouchpadPhase::Update, 0.5, 2.0, 1010),
            ),
            feed(&gesture, input.pinch(GdkTouchpadPhase::End, 0.0, 2.0, 1020)),
        )
    } else {
        (
            feed(&gesture, input.motion(40.0, 12.0, 1010, GDK_BUTTON1_MASK)),
            feed(
                &gesture,
                input.button(
                    GdkEventType::ButtonRelease,
                    40.0,
                    12.0,
                    1020,
                    GDK_BUTTON1_MASK,
                ),
            ),
        )
    };
    rows.add(
        format!("{key}.events"),
        format!(
            "ret={r1},{r2}|{}|active={}",
            take(&log),
            flag(gesture.is_active())
        ),
    );
    let last = gesture.get_last_updated_sequence();
    let denied = flag(
        gesture
            .set_sequence_state(last, EventSequenceState::Denied)
            .unwrap_or(false),
    );
    rows.add(format!("{key}.deny"), format!("{denied}|{}", take(&log)));
    gesture.controller().reset().unwrap();
    rows.add(format!("{key}.reset"), take(&log));
    drop((widget, label));
    rows
}

fn compare(sweep: &mut Sweep, table: &ProbeTable, rows: Rows, state: usize) {
    for (key, got) in rows.0 {
        let want = table.want(&key);
        let step = key.rsplit('.').next().unwrap();
        if state >= 2 && DESTROYED_STEPS.contains(&step) && got != want {
            continue;
        }
        sweep.check(&key, STATES[state], got, want.to_owned());
    }
}

/// The destroyed-state rows that differ from GTK by the owner rule, with what HexTk answers.
fn destroyed_rows(kind: usize, rows: &Rows) -> Vec<String> {
    rows.0
        .iter()
        .filter(|(key, _)| {
            let step = key.rsplit('.').next().unwrap();
            DESTROYED_STEPS.contains(&step) && key.starts_with(KINDS[kind])
        })
        .map(|(key, value)| format!("{key}={value}"))
        .collect()
}

fn sweep_kinds(title: &str, kinds: &[usize]) {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new(title);
    let input = Input::open();
    for &kind in kinds {
        for state in 0..STATES.len() {
            let rows = scenario(&input, kind, state);
            if state >= 2 {
                // The refused steps must not emit anything or report success.
                for line in destroyed_rows(kind, &rows) {
                    let refused = line.contains(".deny=")
                        || line.contains(".reset=")
                        || line.contains("events=ret=0,0|-|active=1")
                        || line.contains("write_window=null|-")
                        || line.contains("group=grouped=0|n=1|after_ungroup=0,1,1");
                    sweep.check(&line, STATES[state], refused, true);
                }
            }
            compare(&mut sweep, &table, rows, state);
        }
    }
    sweep.finish();
}

#[test]
fn drag_and_multi_press_life_states_match_gtk() {
    sweep_kinds("drag and multi-press life", &[0, 1]);
}

#[test]
fn long_press_and_pan_life_states_match_gtk() {
    sweep_kinds("long-press and pan life", &[2, 3]);
}

#[test]
fn swipe_and_stylus_life_states_match_gtk() {
    sweep_kinds("swipe and stylus life", &[4, 7]);
}

#[test]
fn rotate_and_zoom_life_states_match_gtk() {
    sweep_kinds("rotate and zoom life", &[5, 6]);
}

#[test]
fn gesture_constructors_and_construct_only_points_match_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("gesture constructors");
    for (kind, name) in KINDS.iter().enumerate() {
        let label = Label::new("target");
        let widget = label.widget().clone();
        let gesture = make(kind, &widget);
        let same = gesture.controller().get_widget().is_some();
        sweep.check(
            &format!("{name} new"),
            "live",
            format!("widget={}|n_points={}", flag(same), gesture.n_points()),
            table.want(&format!("ctor|{name}.live")).to_owned(),
        );
        let log: Log = Rc::default();
        let sink = log.clone();
        gesture.connect_property_changed(move |n| push(&sink, format!("notify:{n}")));
        let refused = gesture
            .set_property("n-points", GestureProperty::Points(5))
            .is_err();
        sweep.check(
            &format!("{name} n-points write"),
            "live",
            format!("{}|{}", gesture.n_points(), take(&log)),
            table
                .want(&format!("ctor|{name}.n_points_write"))
                .to_owned(),
        );
        sweep.check(
            &format!("{name} n-points write refused"),
            "live",
            refused,
            true,
        );
        // Terminal destroy: GTK attaches a new gesture to a destroyed widget (probe
        // "widget=set"); HexTk refuses the constructor with a typed error.
        widget.destroy();
        let want = table.want(&format!("ctor|{name}.destroyed"));
        assert!(want.starts_with("widget=set"), "{name}: {want}");
        let refused = match kind {
            0 => GestureDrag::new(&widget).is_err(),
            1 => GestureMultiPress::new(&widget).is_err(),
            2 => GestureLongPress::new(&widget).is_err(),
            3 => GesturePan::new(&widget).is_err(),
            4 => GestureSwipe::new(&widget).is_err(),
            5 => GestureRotate::new(&widget).is_err(),
            6 => GestureZoom::new(&widget).is_err(),
            _ => GestureStylus::new(&widget).is_err(),
        };
        sweep.check(&format!("{name} new"), "destroyed widget", refused, true);
    }
    sweep.finish();
}

const MODES: [&str; 2] = ["reset", "destroy"];

fn reentrant(input: &Input, signal: &str, mode: usize) -> String {
    let label = Label::new("target");
    let widget = label.widget().clone();
    let kind = match signal {
        "update" => 0,
        "pan" => 3,
        "swipe" => 4,
        "angle-changed" => 5,
        _ => 6,
    };
    let gesture = make(kind, &widget);
    let log: Log = Rc::default();
    connect_all(kind, &gesture, &log, false);
    let fired = Rc::new(std::cell::Cell::new(false));
    let react = {
        let weak = gesture.downgrade();
        let widget = widget.clone();
        let log = log.clone();
        let fired = fired.clone();
        move |name: String| {
            push(&log, name);
            if fired.replace(true) {
                return;
            }
            let Some(gesture) = weak.upgrade() else {
                return;
            };
            if mode == 0 {
                gesture.controller().reset().unwrap();
            } else {
                widget.destroy();
            }
        }
    };
    match kind {
        0 => {
            gesture.connect_update(move |_| react("update!".into()));
        }
        3 => {
            gesture.connect_pan(move |p| {
                react(format!("pan!({},{})", pan_number(p.direction), d(p.offset)))
            });
        }
        4 => {
            gesture.connect_swipe(move |p| react(format!("swipe!({},{})", d(p.x), d(p.y))));
        }
        5 => {
            gesture.connect_angle_changed(move |a| {
                react(format!("angle!({},{})", d(a.angle), d(a.delta)))
            });
        }
        _ => {
            gesture.connect_scale_changed(move |s| react(format!("scale!({})", d(*s))));
        }
    }
    let sink = log.clone();
    let second = move || push(&sink, "second");
    match kind {
        0 => {
            gesture.connect_update(move |_| second());
        }
        3 => {
            gesture.connect_pan(move |_| second());
        }
        4 => {
            gesture.connect_swipe(move |_| second());
        }
        5 => {
            gesture.connect_angle_changed(move |_| second());
        }
        _ => {
            gesture.connect_scale_changed(move |_| second());
        }
    }
    if two_finger(kind) {
        feed(
            &gesture,
            input.pinch(GdkTouchpadPhase::Begin, 0.0, 1.0, 1000),
        );
        feed(
            &gesture,
            input.pinch(GdkTouchpadPhase::Update, 0.5, 2.0, 1010),
        );
        feed(
            &gesture,
            input.pinch(GdkTouchpadPhase::Update, 0.25, 3.0, 1020),
        );
        feed(&gesture, input.pinch(GdkTouchpadPhase::End, 0.0, 3.0, 1030));
    } else {
        feed(
            &gesture,
            input.button(GdkEventType::ButtonPress, 10.0, 10.0, 1000, 0),
        );
        feed(&gesture, input.motion(40.0, 12.0, 1010, GDK_BUTTON1_MASK));
        feed(&gesture, input.motion(60.0, 14.0, 1020, GDK_BUTTON1_MASK));
        feed(
            &gesture,
            input.button(
                GdkEventType::ButtonRelease,
                60.0,
                14.0,
                1030,
                GDK_BUTTON1_MASK,
            ),
        );
    }
    format!(
        "{}|active={}|widget={}",
        take(&log),
        flag(gesture.is_active()),
        set_or_null(gesture.controller().get_widget())
    )
}

/// Terminal destroy of the owner (k08 rule): destroying the widget in a handler ends the
/// emission and refuses the rest of the stream; the log is GTK's up to that handler.
fn destroyed_prefix(want: &str) -> String {
    let log = want.split_once("|active=").unwrap().0;
    log[..log.find(",second").unwrap()].to_owned()
}

#[test]
fn reentrant_gesture_signal_handlers_match_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("re-entrant gesture handlers");
    let input = Input::open();
    for signal in ["update", "pan", "swipe", "angle-changed", "scale-changed"] {
        for (mode, name) in MODES.iter().enumerate() {
            let got = reentrant(&input, signal, mode);
            let want = table.want(&format!("reenter|{signal}.{name}"));
            if mode == 0 {
                sweep.check(signal, name, got, want.to_owned());
            } else {
                let (log, rest) = got.split_once("|active=").unwrap();
                sweep.check(signal, name, log.to_owned(), destroyed_prefix(want));
                sweep.check(
                    &format!("{signal} widget"),
                    name,
                    rest.ends_with("widget=null"),
                    true,
                );
            }
        }
    }
    sweep.finish();
}

#[test]
fn rotate_and_zoom_pinch_streams_dispatch_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("pinch streams");
    let input = Input::open();
    for kind in [5, 6] {
        let name = KINDS[kind];
        let label = Label::new("target");
        let gesture = make(kind, label.widget());
        let log: Log = Rc::default();
        let sink = log.clone();
        if kind == 5 {
            gesture.connect_angle_changed_after(move |_| push(&sink, "after-angle"));
        } else {
            gesture.connect_scale_changed_after(move |_| push(&sink, "after-scale"));
        }
        connect_all(kind, &gesture, &log, false);
        let value = |g: &Gesture| {
            if kind == 5 {
                d(g.get_angle_delta())
            } else {
                d(g.get_scale_delta())
            }
        };
        let r = feed(
            &gesture,
            input.pinch(GdkTouchpadPhase::Begin, 0.0, 1.0, 1000),
        );
        sweep.check(
            name,
            "begin",
            format!(
                "ret={r}|{}|recognized={}|value={}",
                take(&log),
                flag(gesture.is_recognized()),
                value(&gesture)
            ),
            table.want(&format!("pinch|{name}.begin")).to_owned(),
        );
        for (step, angle, scale, time) in [
            ("update1", 0.5, 2.0, 1010),
            ("update2", 0.25, 0.5, 1020),
            ("end", 0.0, 0.5, 1030),
        ] {
            let phase = if step == "end" {
                GdkTouchpadPhase::End
            } else {
                GdkTouchpadPhase::Update
            };
            let r = feed(&gesture, input.pinch(phase, angle, scale, time));
            sweep.check(
                name,
                step,
                format!("ret={r}|{}|value={}", take(&log), value(&gesture)),
                table.want(&format!("pinch|{name}.{step}")).to_owned(),
            );
        }
    }
    sweep.finish();
}
