//! Module: hex_toolkit.tests.verify_smoke.s02.inputs
//! Purpose: Smoke EntryBuffer, EntryCompletion, EventController and the key, motion, scroll
//! and pad controllers.
//! Created: 2026-11-16
//! Architecture: The buffer is the toolkit's EditableBuffer; completion runs against an Entry
//! and a one-column list store with its popup disabled, so no window is presented. Controllers
//! attach to plain labels and receive synthetic GdkEvents through handle_event.

use crate::fixture::{NameLog, on_scenario_stack, same_widget};
use hex_toolkit::action::WidgetActionGroup;
use hex_toolkit::cell_area::CellAreaBox;
use hex_toolkit::column_store::{ColumnListStore, ColumnModel, ColumnType, ColumnValue};
use hex_toolkit::editable::{EditableBuffer, EditableBufferProperty, MAX_EDITABLE_CHARACTERS};
use hex_toolkit::entry::Entry;
use hex_toolkit::entry_completion::{CompletionMatcher, EntryCompletion};
use hex_toolkit::event_controller::{
    ControllerError, ControllerInputMethod, ControllerProperty, ControllerScrollFlags,
    EventControllerKey, EventControllerMotion, EventControllerScroll, PadActionEntry,
    PadActionType, PadController, PadControllerProperty, PadControllerPropertyValue,
    PropagationPhase,
};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::widget::Label;
use hex_toolkit::{WidgetState, Window};
use std::cell::Cell;
use std::rc::Rc;

const BUFFER_TEXT: &str = "hello";
const MAX_LENGTH: i32 = 3;
const KEY_A: u32 = 0x61;
const KEYCODE_A: u16 = 38;
const SHIFT_MASK: u32 = 1;
const KEY_GROUP: u8 = 1;
const MINIMUM_KEY_LENGTH: usize = 2;
const WORDS: [&str; 3] = ["apple", "applet", "banana"];

fn buffer_log(buffer: &EditableBuffer) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    buffer.connect_property_notify(move |property| {
        sink.push(match property {
            EditableBufferProperty::Text => "text",
            EditableBufferProperty::Length => "length",
            EditableBufferProperty::MaxLength => "max-length",
        })
    });
    log
}

fn words() -> ColumnModel {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for word in WORDS {
        let iter = store.append().unwrap();
        store
            .set_value(&iter, 0, ColumnValue::String(Some(word.to_owned())))
            .unwrap();
    }
    store.model().clone()
}

fn key_event(event_type: GdkEventType, state: u32) -> GdkEvent {
    let mut event = GdkEvent::new(event_type);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state,
            keyval: KEY_A,
            hardware_keycode: KEYCODE_A,
            group: KEY_GROUP,
            is_modifier: false,
            text: b"a".to_vec(),
        })
        .unwrap();
    event
}

/// A label kept alive by the caller; dropping the label destroys its widget.
fn target() -> (Label, WidgetState) {
    let label = Label::new("target");
    let widget = label.widget().clone();
    (label, widget)
}

/// An input method that consumes nothing and counts resets.
struct CountingMethod(Rc<Cell<u32>>);

impl ControllerInputMethod for CountingMethod {
    fn filter_keypress(&self, _event: &GdkEvent) -> bool {
        false
    }

    fn reset(&self) -> Result<(), ControllerError> {
        self.0.set(self.0.get() + 1);
        Ok(())
    }
}

#[test]
fn entry_buffer_defaults_and_edits() {
    let buffer = EditableBuffer::new(BUFFER_TEXT).unwrap();
    assert_eq!(buffer.text(), BUFFER_TEXT);
    assert_eq!(buffer.length(), BUFFER_TEXT.len());
    assert_eq!(buffer.byte_length(), BUFFER_TEXT.len());
    assert_eq!(buffer.get_max_length(), 0);
    let empty = EditableBuffer::new("").unwrap();
    assert_eq!((empty.text(), empty.length()), (String::new(), 0));
    assert!(EditableBuffer::new("bad\0text").is_err());
    let wide = EditableBuffer::new("ñandú").unwrap();
    assert_eq!(wide.length(), 5);
    assert_eq!(
        wide.byte_length(),
        "ñandú".len(),
        "get_bytes counts UTF-8 bytes"
    );

    let log = buffer_log(&buffer);
    let inserted = Rc::new(std::cell::RefCell::new(Vec::new()));
    let deleted = Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = inserted.clone();
    buffer.connect_inserted_text(move |event| sink.borrow_mut().push(event.clone()));
    let sink = deleted.clone();
    buffer.connect_deleted_text(move |event| sink.borrow_mut().push(*event));
    assert_eq!(buffer.insert_text(BUFFER_TEXT.len(), " world").unwrap(), 6);
    assert_eq!(buffer.text(), "hello world");
    assert_eq!(inserted.borrow().len(), 1);
    assert_eq!(inserted.borrow()[0].position, BUFFER_TEXT.len());
    assert_eq!(log.count("text"), 1);
    assert_eq!(log.count("length"), 1);
    assert_eq!(buffer.delete_text(0, Some(6)).unwrap(), 6);
    assert_eq!(buffer.text(), "world");
    assert_eq!(deleted.borrow()[0].characters, 6);
    assert_eq!(buffer.delete_text(2, Some(2)).unwrap(), 0, "an empty range");
    assert!(buffer.delete_text(3, Some(1)).is_err(), "a reversed range");
    assert!(buffer.insert_text(0, "a\0b").is_err());

    log.clear();
    buffer.set_text("again").unwrap();
    assert_eq!(buffer.text(), "again");
    assert_eq!(log.count("text"), 1, "set_text coalesces its notifications");
    buffer.set_max_length_clamped(MAX_LENGTH);
    buffer.set_max_length_clamped(MAX_LENGTH);
    assert_eq!(buffer.get_max_length(), MAX_LENGTH as usize);
    assert_eq!(buffer.text(), "aga", "excess text is truncated");
    // GTK 3.24.52 notifies only the change; the equal second call is silent (gtk-k03 probe).
    assert_eq!(log.count("max-length"), 1);
    assert_eq!(
        buffer.insert_text(0, "zz").unwrap(),
        0,
        "the limit refuses more"
    );
    buffer.set_max_length_clamped(-1);
    assert_eq!(buffer.get_max_length(), 0, "negative clamps to unlimited");
    buffer.set_max_length_clamped(i32::MAX);
    assert_eq!(buffer.get_max_length(), MAX_EDITABLE_CHARACTERS);
}

#[test]
fn entry_completion_defaults_and_round_trips() {
    on_scenario_stack(|| {
        let completion = EntryCompletion::new().unwrap();
        assert!(completion.get_entry().is_none());
        assert!(completion.get_model().is_none());
        assert_eq!(completion.get_text_column(), None);
        assert_eq!(completion.get_minimum_key_length(), 1);
        assert!(!completion.get_inline_completion());
        assert!(!completion.get_inline_selection());
        assert!(completion.get_popup_completion());
        assert!(completion.get_popup_set_width());
        assert!(completion.get_popup_single_match());
        assert_eq!(completion.get_completion_prefix(), None);
        let _ = completion.cell_area();

        let area = CellAreaBox::new().unwrap().area();
        let with_area = EntryCompletion::new_with_area(area.clone()).unwrap();
        assert!(with_area.cell_area() == area);

        let model = words();
        completion.set_model(Some(model.clone())).unwrap();
        assert!(
            completion
                .get_model()
                .is_some_and(|current| current.same_model(&model))
        );
        completion.set_text_column(Some(0)).unwrap();
        assert_eq!(completion.get_text_column(), Some(0));
        assert_eq!(completion.cell_layout().get_cells().len(), 1);
        assert!(completion.set_text_column(Some(3)).is_err());
        completion.set_minimum_key_length(MINIMUM_KEY_LENGTH);
        assert_eq!(completion.get_minimum_key_length(), MINIMUM_KEY_LENGTH);
        completion.set_inline_completion(true);
        completion.set_inline_selection(true);
        assert!(completion.get_inline_completion() && completion.get_inline_selection());

        let log = NameLog::default();
        let sink = log.clone();
        completion.connect_popup_property_notify(move |change| sink.push(change.property));
        for _ in 0..2 {
            completion.set_popup_completion(false).unwrap();
            completion.set_popup_set_width(false);
            completion.set_popup_single_match(false).unwrap();
        }
        assert!(!completion.get_popup_completion());
        assert!(!completion.get_popup_set_width());
        assert!(!completion.get_popup_single_match());
        for name in ["popup-completion", "popup-set-width", "popup-single-match"] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        assert!(!completion.popup_property("popup-completion").unwrap());
        assert!(completion.popup_property("no-such-property").is_err());
        completion.set_model(None).unwrap();
        assert!(completion.get_model().is_none());
    });
}

#[test]
fn entry_completion_matches_prefix_and_actions() {
    on_scenario_stack(|| {
        let completion = EntryCompletion::new().unwrap();
        let entry = Entry::new("ap").unwrap();
        assert!(completion.complete().is_err(), "an entry is required");
        completion.set_entry(Some(&entry)).unwrap();
        assert!(
            completion
                .get_entry()
                .is_some_and(|current| same_widget(&current.widget(), &entry.widget()))
        );
        assert!(completion.complete().is_err(), "a model is required");
        completion.set_model(Some(words())).unwrap();
        completion.set_text_column(Some(0)).unwrap();
        completion.set_popup_completion(false).unwrap();

        let capture = completion.complete().unwrap();
        assert_eq!(capture.key(), "ap");
        assert_eq!(capture.matches().len(), 2);
        assert!(!capture.popup_requested(), "popup completion is off");
        assert_eq!(
            completion.compute_prefix("ap").unwrap().as_deref(),
            Some("apple")
        );
        let prefixes = Rc::new(Cell::new(0));
        let counter = prefixes.clone();
        completion.connect_insert_prefix(move |_| {
            counter.set(counter.get() + 1);
            false
        });
        assert!(completion.insert_prefix().unwrap());
        assert_eq!(prefixes.get(), 1);
        assert_eq!(entry.get_text().unwrap(), "apple");

        let misses = Rc::new(Cell::new(0));
        let counter = misses.clone();
        completion.connect_no_matches(move |_| counter.set(counter.get() + 1));
        entry.set_text("zzz").unwrap();
        assert!(completion.complete().unwrap().matches().is_empty());
        assert_eq!(misses.get(), 1);
        let matcher: CompletionMatcher = Rc::new(|request| request.text.contains("nan"));
        completion.set_match_func(Some(matcher));
        assert_eq!(completion.complete().unwrap().matches().len(), 1);
        completion.set_match_func(None);

        completion.insert_action_text(0, "Search").unwrap();
        completion.insert_action_markup(-1, "<b>More</b>").unwrap();
        assert_eq!(completion.actions().len(), 2);
        assert!(completion.actions()[1].markup);
        let activated = Rc::new(Cell::new(0));
        let counter = activated.clone();
        completion.connect_action_activated(move |event| {
            assert_eq!(event.index, 0);
            counter.set(counter.get() + 1);
        });
        completion.activate_action(0).unwrap();
        assert_eq!(activated.get(), 1);
        assert_eq!(completion.delete_action(0).unwrap().text, "Search");
        assert!(completion.delete_action(1).is_err(), "out of range");
        completion.set_entry(None).unwrap();
        assert!(completion.get_entry().is_none());
    });
}

#[test]
fn event_controller_phase_widget_and_reset() {
    let (_label, widget) = target();
    let key = EventControllerKey::new(&widget).unwrap();
    let controller = key.controller();
    assert_eq!(controller.get_propagation_phase(), PropagationPhase::Bubble);
    assert!(
        controller
            .get_widget()
            .is_some_and(|current| same_widget(&current, &widget))
    );
    assert!(matches!(
        controller.get_property("widget").unwrap(),
        ControllerProperty::Widget(Some(_))
    ));
    let phases = Rc::new(Cell::new(0));
    let counter = phases.clone();
    controller.connect_phase_changed(move |_| counter.set(counter.get() + 1));
    for _ in 0..2 {
        controller
            .set_propagation_phase(PropagationPhase::Capture)
            .unwrap();
    }
    assert_eq!(
        controller.get_propagation_phase(),
        PropagationPhase::Capture
    );
    assert_eq!(phases.get(), 1);
    controller
        .set_property(
            "propagation-phase",
            ControllerProperty::Phase(PropagationPhase::Target),
        )
        .unwrap();
    assert!(matches!(
        controller.get_property("propagation-phase").unwrap(),
        ControllerProperty::Phase(PropagationPhase::Target)
    ));
    assert!(
        controller
            .set_property("widget", ControllerProperty::Widget(None))
            .is_err(),
        "widget is construct-only"
    );

    let pressed = Rc::new(Cell::new(0));
    let counter = pressed.clone();
    key.connect_key_pressed(move |event| {
        assert_eq!(event.keyval, KEY_A);
        counter.set(counter.get() + 1);
        true
    });
    assert!(
        controller
            .handle_event(&key_event(GdkEventType::KeyPress, 0))
            .unwrap()
    );
    assert_eq!(pressed.get(), 1);
    assert!(
        !controller
            .handle_event(&GdkEvent::new(GdkEventType::MotionNotify))
            .unwrap(),
        "a key controller ignores motion"
    );
    controller.reset().unwrap();
    assert!(controller.detach().unwrap());
    assert!(controller.get_widget().is_none());
    assert!(
        controller
            .handle_event(&key_event(GdkEventType::KeyPress, 0))
            .is_err(),
        "a detached controller has no widget"
    );
}

#[test]
fn event_controller_key_signals_im_and_forward() {
    let (_label, widget) = target();
    let key = EventControllerKey::new(&widget).unwrap();
    assert_eq!(key.get_group(), 0, "no current event");
    assert!(key.get_im_context().is_none());
    assert!(
        key.forward(&widget).is_err(),
        "forward needs a current event"
    );

    let resets = Rc::new(Cell::new(0));
    key.set_im_context(Some(Rc::new(CountingMethod(resets.clone()))))
        .unwrap();
    assert!(key.get_im_context().is_some());
    key.set_im_context(None).unwrap();
    assert_eq!(resets.get(), 1, "the replaced method is reset");
    assert!(key.get_im_context().is_none());

    let log = NameLog::default();
    let groups = Rc::new(Cell::new(u32::MAX));
    let sink = log.clone();
    key.connect_modifiers(move |_| {
        sink.push("modifiers");
        false
    });
    let sink = log.clone();
    let observed = groups.clone();
    let probe = key.clone();
    key.connect_key_pressed(move |_| {
        sink.push("key-pressed");
        observed.set(probe.get_group());
        false
    });
    let sink = log.clone();
    key.connect_key_released(move |_| sink.push("key-released"));
    let sink = log.clone();
    key.connect_focus_in(move |_| sink.push("focus-in"));
    let sink = log.clone();
    key.connect_focus_out(move |_| sink.push("focus-out"));

    let controller = key.controller();
    controller
        .handle_event(&key_event(GdkEventType::KeyPress, SHIFT_MASK))
        .unwrap();
    controller
        .handle_event(&key_event(GdkEventType::KeyRelease, SHIFT_MASK))
        .unwrap();
    assert_eq!(log.count("key-pressed"), 1);
    assert_eq!(log.count("key-released"), 1);
    assert_eq!(log.count("modifiers"), 1, "the state changed once");
    assert_eq!(
        groups.get(),
        u32::from(KEY_GROUP),
        "the group of the current event"
    );
    for in_ in [true, false] {
        let mut focus = GdkEvent::new(GdkEventType::FocusChange);
        focus.set_payload(GdkEventPayload::Focus { in_ }).unwrap();
        controller.handle_event(&focus).unwrap();
    }
    assert_eq!(log.count("focus-in"), 1);
    assert_eq!(log.count("focus-out"), 1);
}

#[test]
fn event_controller_motion_and_scroll() {
    let (_label, widget) = target();
    let motion = EventControllerMotion::new(&widget).unwrap();
    assert!(
        motion
            .controller()
            .get_widget()
            .is_some_and(|current| same_widget(&current, &widget))
    );
    let handler = motion.connect_motion(|_| {});
    assert!(motion.disconnect(handler));

    let scroll = EventControllerScroll::new(&widget, ControllerScrollFlags::VERTICAL).unwrap();
    assert_eq!(scroll.get_flags(), ControllerScrollFlags::VERTICAL);
    let changes = Rc::new(Cell::new(0));
    let counter = changes.clone();
    scroll.connect_flags_changed(move |_| counter.set(counter.get() + 1));
    let flags = ControllerScrollFlags::BOTH_AXES.union(ControllerScrollFlags::KINETIC);
    scroll.set_flags(flags);
    scroll.set_flags(flags);
    assert_eq!(scroll.get_flags(), flags);
    assert!(
        scroll
            .get_flags()
            .contains(ControllerScrollFlags::HORIZONTAL)
    );
    assert_eq!(changes.get(), 1);
    let (_dropped_label, dropped) = target();
    dropped.destroy();
    assert!(EventControllerScroll::new(&dropped, flags).is_err());
    assert!(EventControllerMotion::new(&dropped).is_err());
}

#[test]
fn pad_controller_actions_and_properties() {
    on_scenario_stack(|| {
        let window = Window::new();
        let group = WidgetActionGroup::new();
        let pad = PadController::new(&window, group.clone(), None).unwrap();
        assert_eq!(
            pad.controller().get_propagation_phase(),
            PropagationPhase::Capture
        );
        assert!(matches!(
            pad.get_property(PadControllerProperty::ActionGroup),
            PadControllerPropertyValue::ActionGroup(current) if current.same_group(&group)
        ));
        assert!(matches!(
            pad.get_property(PadControllerProperty::Pad),
            PadControllerPropertyValue::Pad(None)
        ));
        assert!(
            pad.set_property(
                PadControllerProperty::Pad,
                PadControllerPropertyValue::Pad(None)
            )
            .is_err(),
            "construct-only"
        );

        pad.set_action(PadActionType::Button, 0, -1, "Undo", "undo")
            .unwrap();
        pad.set_action_entries(&[PadActionEntry {
            action_type: PadActionType::Ring,
            index: -1,
            mode: -1,
            label: "Zoom".to_owned(),
            action_name: "zoom".to_owned(),
        }])
        .unwrap();
        assert_eq!(
            pad.action_for(PadActionType::Button, 0, 3)
                .map(|entry| entry.action_name),
            Some("undo".to_owned())
        );
        assert!(pad.action_for(PadActionType::Button, 1, 0).is_none());
        assert!(
            pad.action_for(PadActionType::Ring, 2, 1).is_some(),
            "-1 matches any"
        );
        assert!(
            pad.set_action(PadActionType::Strip, 0, 0, "Empty", "")
                .is_err(),
            "an action name is required"
        );
        window.widget().destroy();
    });
}
