//! Module: hex_toolkit.tests.verify_smoke.s03.gestures
//! Purpose: Smoke the gesture family (Gesture, GestureSingle, Drag, LongPress, MultiPress, Pan,
//! Rotate, Swipe, Stylus, Zoom) and the input methods IMContext, IMContextSimple and
//! IMMulticontext.
//! Created: 2026-11-16
//! Architecture: Gestures attach to plain labels and are checked idle, without device events
//! (event-driven recognition belongs to deep tests); notify names come from the gesture's
//! property-changed signal. Input methods use private compose and module registries, and the
//! abstract IMContext is exercised through ImContextSimple.

use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::MenuEnvironment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::entry::{EntryInputHints, EntryInputPurpose};
use hex_toolkit::gdk_device::GdkAxisUse;
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::gesture::{
    DEFAULT_LONG_PRESS_DELAY_FACTOR, EventSequenceState, Gesture, GestureDrag, GestureKind,
    GestureLongPress, GestureMultiPress, GesturePan, GestureProperty, GestureRotate, GestureSingle,
    GestureStylus, GestureSwipe, GestureZoom, MAX_LONG_PRESS_DELAY_FACTOR,
};
use hex_toolkit::im_context::{
    ImComposeKeyPolicy, ImComposeRegistry, ImContextSimple, ImModuleRegistry, ImMulticontext,
    ImProperty,
};
use hex_toolkit::widget::Label;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const SECONDARY_BUTTON: u32 = 3;
const DELAY_FACTOR: f64 = 1.5;
const PRESS_AREA: GdkRectangle = GdkRectangle {
    x: 1,
    y: 2,
    width: 30,
    height: 40,
};
const KEY_DEAD_ACUTE: u16 = 0xfe51;
const KEY_A: u16 = 0x61;
const KEYCODE_A: u16 = 38;
const A_ACUTE: char = '\u{e1}';
const COMPOSE_KEYS: usize = 2;
const CURSOR_RECT: GdkRectangle = GdkRectangle {
    x: 4,
    y: 5,
    width: 1,
    height: 12,
};
// GTK's id of its built-in simple context (gtk-k03 probe im_sweep: get_context_id).
const SIMPLE_MODULE: &str = "gtk-im-context-simple";

fn gesture_log(gesture: &Gesture) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    gesture.connect_property_changed(move |name| sink.push(name));
    log
}

fn key_press(keyval: u16, text: &str) -> GdkEvent {
    let mut event = GdkEvent::new(GdkEventType::KeyPress);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state: 0,
            keyval: u32::from(keyval),
            hardware_keycode: KEYCODE_A,
            group: 0,
            is_modifier: false,
            text: text.as_bytes().to_vec(),
        })
        .unwrap();
    event
}

#[test]
fn gesture_base_queries_groups_and_states() {
    let label = Label::new("target");
    let widget = label.widget();
    assert!(
        Gesture::new(&widget, 0).is_err(),
        "n-points must be positive"
    );
    let gesture = Gesture::new(&widget, 2).unwrap();
    assert_eq!(gesture.kind(), GestureKind::Basic);
    assert_eq!(gesture.n_points(), 2);
    assert!(matches!(
        gesture.get_property("n-points"),
        Ok(GestureProperty::Points(2))
    ));
    assert!(gesture.get_device().is_none());
    assert!(gesture.get_window().is_none());
    assert!(matches!(
        gesture.get_property("window"),
        Ok(GestureProperty::Window(None))
    ));
    assert!(gesture.get_last_updated_sequence().is_none());
    assert!(gesture.get_last_event(None).is_none());
    assert!(gesture.get_point(None).is_none());
    assert_eq!(gesture.get_sequence_state(None), EventSequenceState::None);
    assert!(gesture.get_sequences().is_empty());
    assert!(!gesture.handles_sequence(None));
    assert!(!gesture.is_active() && !gesture.is_recognized());
    assert!(gesture.get_bounding_box().unwrap().is_none());
    assert!(gesture.get_bounding_box_center().unwrap().is_none());
    assert!(!gesture.set_state(EventSequenceState::Claimed).unwrap());
    assert!(
        !gesture
            .set_sequence_state(None, EventSequenceState::Claimed)
            .unwrap(),
        "an unhandled sequence keeps its state"
    );
    let log = gesture_log(&gesture);
    gesture.set_window(None).unwrap();
    assert_eq!(log.len(), 0, "an unchanged window does not notify");
    assert!(gesture.get_property("missing").is_err());

    assert_eq!(
        gesture.get_group().len(),
        1,
        "a gesture starts in its own group"
    );
    let other = Gesture::new(&widget, 1).unwrap();
    other.group(&gesture).unwrap();
    assert!(other.is_grouped_with(&gesture));
    assert_eq!(gesture.get_group().len(), 2);
    let stranger = Label::new("other");
    let foreign = Gesture::new(&stranger.widget(), 1).unwrap();
    assert!(foreign.group(&gesture).is_err(), "groups share one widget");
    other.ungroup();
    assert!(!other.is_grouped_with(&gesture));
    assert_eq!(gesture.get_group().len(), 1);

    let begins = Rc::new(Cell::new(0));
    let counter = begins.clone();
    gesture.connect_begin(move |_| counter.set(counter.get() + 1));
    assert_eq!(begins.get(), 0, "no sequence, no begin");
    drop(label);
    assert!(
        !gesture.is_active(),
        "queries stay safe after the widget goes"
    );
}

#[test]
fn gesture_single_button_exclusive_and_touch_only() {
    let label = Label::new("target");
    let single = GestureSingle::new(&label.widget()).unwrap();
    assert_eq!(single.kind(), GestureKind::Single);
    assert_eq!(single.get_button(), 1, "GDK_BUTTON_PRIMARY");
    assert!(!single.get_exclusive() && !single.get_touch_only());
    assert_eq!(single.get_current_button(), 0);
    assert!(single.get_current_sequence().is_none());

    let log = gesture_log(&single);
    for _ in 0..2 {
        single.set_button(SECONDARY_BUTTON);
        single.set_exclusive(true);
        single.set_touch_only(true);
    }
    assert_eq!(single.get_button(), SECONDARY_BUTTON);
    assert!(single.get_exclusive() && single.get_touch_only());
    for name in ["button", "exclusive", "touch-only"] {
        assert_eq!(log.count(name), 1, "{name}");
    }
    single
        .set_property("button", GestureProperty::Button(0))
        .unwrap();
    assert_eq!(single.get_button(), 0, "zero listens to any button");
    assert!(matches!(
        single.get_property("exclusive"),
        Ok(GestureProperty::Bool(true))
    ));
    assert!(
        single
            .set_property("button", GestureProperty::Bool(true))
            .is_err()
    );
}

#[test]
fn gesture_subtypes_construct_idle() {
    on_scenario_stack(|| {
        let label = Label::new("target");
        let widget = label.widget();

        let drag = GestureDrag::new(&widget).unwrap();
        assert_eq!(drag.kind(), GestureKind::Drag);
        assert!(drag.get_start_point().is_none() && drag.get_offset().is_none());

        let long_press = GestureLongPress::new(&widget).unwrap();
        assert_eq!(long_press.delay_factor(), DEFAULT_LONG_PRESS_DELAY_FACTOR);
        let log = gesture_log(&long_press);
        for _ in 0..2 {
            long_press.set_delay_factor(DELAY_FACTOR).unwrap();
        }
        assert_eq!(log.count("delay-factor"), 1);
        assert!(matches!(
            long_press.get_property("delay-factor"),
            Ok(GestureProperty::DelayFactor(factor)) if factor == DELAY_FACTOR
        ));
        assert!(
            long_press
                .set_delay_factor(MAX_LONG_PRESS_DELAY_FACTOR + 1.0)
                .is_err()
        );

        let multi = GestureMultiPress::new(&widget).unwrap();
        assert!(multi.get_area().is_none());
        multi.set_area(Some(PRESS_AREA));
        assert_eq!(multi.get_area(), Some(PRESS_AREA));
        multi.set_area(None);
        assert!(multi.get_area().is_none());

        let pan = GesturePan::new_with_orientation(&widget, BoxOrientation::Vertical).unwrap();
        assert_eq!(pan.get_orientation(), BoxOrientation::Vertical);
        let log = gesture_log(&pan);
        for _ in 0..2 {
            pan.set_orientation(BoxOrientation::Horizontal);
        }
        assert_eq!(log.count("orientation"), 1);
        assert!(matches!(
            pan.get_property("orientation"),
            Ok(GestureProperty::Orientation(BoxOrientation::Horizontal))
        ));
        assert_eq!(
            GesturePan::new(&widget).unwrap().get_orientation(),
            BoxOrientation::Horizontal
        );

        let rotate = GestureRotate::new(&widget).unwrap();
        assert_eq!(rotate.n_points(), 2);
        assert_eq!(rotate.get_angle_delta(), 0.0);
        let zoom = GestureZoom::new(&widget).unwrap();
        assert_eq!(zoom.n_points(), 2);
        assert_eq!(zoom.get_scale_delta(), 1.0);
        let swipe = GestureSwipe::new(&widget).unwrap();
        assert!(swipe.get_velocity().is_none());
        let stylus = GestureStylus::new(&widget).unwrap();
        assert!(stylus.get_device_tool().is_none());
        assert!(stylus.get_axis(GdkAxisUse::Pressure).unwrap().is_none());
        assert!(
            stylus
                .get_axes(&[GdkAxisUse::X, GdkAxisUse::Y])
                .unwrap()
                .is_none()
        );
    });
}

#[test]
fn im_context_simple_composes_and_reports_surrounding() {
    let simple =
        ImContextSimple::with_registry(ImComposeRegistry::new(), ImComposeKeyPolicy::default());
    let context = simple.context();
    let table = [KEY_DEAD_ACUTE, KEY_A, 0, A_ACUTE as u16];
    simple.add_table(&table, COMPOSE_KEYS, 1).unwrap();
    assert!(
        simple.add_table(&table, 0, 1).is_err(),
        "zero-length sequences"
    );
    assert!(
        simple.add_table(&table, COMPOSE_KEYS, 2).is_err(),
        "short data"
    );
    let missing = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("smoke-no-compose");
    assert!(simple.add_compose_file(&missing).is_err());

    assert_eq!(context.get_preedit_string().unwrap().text, "");
    let commits = Rc::new(RefCell::new(Vec::new()));
    let sink = commits.clone();
    context.connect_commit(move |text| sink.borrow_mut().push(text.clone()));
    let preedit = Rc::new(Cell::new(0));
    let counter = preedit.clone();
    context.connect_preedit_changed(move |_| counter.set(counter.get() + 1));
    context.focus_in().unwrap();
    assert!(
        context
            .filter_keypress(&key_press(KEY_DEAD_ACUTE, ""))
            .unwrap()
    );
    assert!(
        preedit.get() >= 1,
        "a pending compose key updates the preedit"
    );
    assert!(context.filter_keypress(&key_press(KEY_A, "a")).unwrap());
    assert_eq!(*commits.borrow(), [A_ACUTE.to_string()]);
    context.reset().unwrap();
    context.focus_out().unwrap();
    context.set_cursor_location(CURSOR_RECT).unwrap();
    // GTK passes a negative size to the class (gtk-k03 probe im_vfuncs).
    context
        .set_cursor_location(GdkRectangle {
            width: -1,
            ..CURSOR_RECT
        })
        .unwrap();
    context.set_use_preedit(false).unwrap();
    context.set_client_window(None).unwrap();

    let retrieves = Rc::new(Cell::new(0));
    let counter = retrieves.clone();
    let weak = context.downgrade();
    context.connect_retrieve_surrounding(move |_| {
        counter.set(counter.get() + 1);
        if let Some(context) = weak.upgrade() {
            let _ = context.set_surrounding("abc", -1, 1);
        }
        true
    });
    let surrounding = context.get_surrounding().unwrap().expect("handler answers");
    assert_eq!(
        (surrounding.text.as_str(), surrounding.cursor_bytes),
        ("abc", 1)
    );
    assert_eq!(retrieves.get(), 1);
    assert!(
        context.set_surrounding("abc", -1, 9).is_err(),
        "cursor past text"
    );
    let deletes = Rc::new(RefCell::new(Vec::new()));
    let sink = deletes.clone();
    context.connect_delete_surrounding(move |request| {
        sink.borrow_mut()
            .push((request.offset_characters, request.count_characters));
        true
    });
    assert!(context.delete_surrounding(-1, 1).unwrap());
    assert_eq!(*deletes.borrow(), [(-1, 1)]);

    let properties = Rc::new(Cell::new(0));
    let counter = properties.clone();
    context.connect_property_changed(move |_| counter.set(counter.get() + 1));
    assert!(matches!(
        context.property("input-purpose"),
        Ok(ImProperty::InputPurpose(EntryInputPurpose::FreeForm))
    ));
    assert!(matches!(
        context.property("input-hints"),
        Ok(ImProperty::InputHints(hints)) if hints == EntryInputHints::default()
    ));
    for _ in 0..2 {
        context.set_property(ImProperty::InputPurpose(EntryInputPurpose::Digits));
    }
    assert_eq!(properties.get(), 1);
    assert!(matches!(
        context.property("input-purpose"),
        Ok(ImProperty::InputPurpose(EntryInputPurpose::Digits))
    ));
    assert!(context.property("missing").is_err());

    let events = Rc::new(RefCell::new(Vec::new()));
    for (name, signal) in [("start", 0), ("end", 1)] {
        let sink = events.clone();
        if signal == 0 {
            context.connect_preedit_start(move |_| sink.borrow_mut().push(name));
        } else {
            context.connect_preedit_end(move |_| sink.borrow_mut().push(name));
        }
    }
    context.emit_preedit_start().unwrap();
    context.emit_preedit_end().unwrap();
    assert_eq!(*events.borrow(), ["start", "end"]);
    let default = ImContextSimple::new();
    assert_eq!(default.context().get_preedit_string().unwrap().text, "");
}

#[test]
fn im_multicontext_selects_modules_and_menu_items() {
    let registry = ImModuleRegistry::new(ImComposeRegistry::new());
    assert!(
        registry
            .modules()
            .iter()
            .any(|module| module.id == SIMPLE_MODULE)
    );
    let multi = ImMulticontext::new(registry.clone());
    assert!(multi.context().as_multicontext().is_some());
    multi.set_context_id(Some(SIMPLE_MODULE)).unwrap();
    multi.context().focus_in().unwrap();
    assert_eq!(multi.get_context_id().as_deref(), Some(SIMPLE_MODULE));
    assert!(multi.set_context_id(Some("bad\0id")).is_err());
    multi.set_context_id(None).unwrap();
    multi.context().reset().unwrap();
    assert!(
        multi.get_context_id().is_some(),
        "None restores the default module"
    );

    let menus = MenuEnvironment::default();
    let menu = hex_toolkit::Menu::new(&menus).unwrap();
    let appended = multi.append_menuitems(&menu.shell()).unwrap();
    assert_eq!(
        appended,
        registry.modules().len() + 2,
        "System, None and one row per module (probe gtk3-s06 im6 menu rows)"
    );
    assert_eq!(menu.shell().items().len(), appended);
}
