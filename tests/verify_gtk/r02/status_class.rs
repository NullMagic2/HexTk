//! Module: hex_toolkit.tests.verify_gtk.r02.status_class
//! Purpose: Verify the GtkStatusIcon class handlers (activate, popup_menu, button press and
//! release, scroll, query_tooltip, size_changed): their order around the signal handlers, their
//! boundary arguments and the stop on a true handler, against GTK 3.24.
//! Created: 2026-11-26
//! Architecture: A logging StatusIconClass and handlers (false, then true) record emissions as
//! V/probes/gtk2-r02/status_class.c's subclass (probes/status_class.out). Activate and
//! popup-menu are RUN_FIRST; the others RUN_LAST with the true-handled accumulator. Event
//! types and scroll directions print GTK's enum numbers.

use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::gdk_event::{
    GdkEvent, GdkEventPayload, GdkEventType, GdkPointerEvent, GdkScrollDirection,
};
use hex_toolkit::status_icon::{StatusIcon, StatusIconClass, StatusIconError, StatusIconEvent};
use hex_toolkit::tooltip::Tooltip;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/status_class.out");
const KEY_FIELDS: usize = 2;
const ICON_ID: &str = "verify-gtk-r02-class";

type Log = Rc<RefCell<Vec<String>>>;

struct LogClass(Log);

fn event_code(event: &GdkEvent) -> i32 {
    event.get_event_type() as i32
}

fn direction_code(direction: GdkScrollDirection) -> i32 {
    match direction {
        GdkScrollDirection::Up => 0,
        GdkScrollDirection::Down => 1,
        GdkScrollDirection::Left => 2,
        GdkScrollDirection::Right => 3,
        GdkScrollDirection::Smooth => 4,
    }
}

impl StatusIconClass for LogClass {
    fn activate(&self, _icon: &StatusIcon) -> Result<(), StatusIconError> {
        self.0.borrow_mut().push("class:activate".to_owned());
        Ok(())
    }

    fn popup_menu(
        &self,
        _icon: &StatusIcon,
        event: &StatusIconEvent,
    ) -> Result<(), StatusIconError> {
        if let StatusIconEvent::PopupMenu {
            button, timestamp, ..
        } = event
        {
            let (button, time) = (button.unwrap_or(0), timestamp.unwrap_or(0));
            self.0
                .borrow_mut()
                .push(format!("class:popup-menu {button} {time}"));
        }
        Ok(())
    }

    fn button_press_event(
        &self,
        _icon: &StatusIcon,
        event: &GdkEvent,
    ) -> Result<bool, StatusIconError> {
        let button = event.get_button().unwrap_or(0);
        self.0
            .borrow_mut()
            .push(format!("class:button-press {} {button}", event_code(event)));
        Ok(false)
    }

    fn button_release_event(
        &self,
        _icon: &StatusIcon,
        event: &GdkEvent,
    ) -> Result<bool, StatusIconError> {
        let button = event.get_button().unwrap_or(0);
        self.0.borrow_mut().push(format!(
            "class:button-release {} {button}",
            event_code(event)
        ));
        Ok(false)
    }

    fn query_tooltip(
        &self,
        _icon: &StatusIcon,
        x: i32,
        y: i32,
        keyboard: bool,
        _tooltip: &Tooltip,
    ) -> Result<bool, StatusIconError> {
        let keyboard = i32::from(keyboard);
        self.0
            .borrow_mut()
            .push(format!("class:query-tooltip {x} {y} {keyboard}"));
        Ok(false)
    }

    fn scroll_event(&self, _icon: &StatusIcon, event: &GdkEvent) -> Result<bool, StatusIconError> {
        // The class reads the event's direction field, as GTK's handler reads e->direction
        // (gdk_event_get_scroll_direction refuses smooth scrolls).
        let direction = match event.payload() {
            GdkEventPayload::Scroll { direction, .. } => direction_code(*direction),
            _ => -1,
        };
        self.0
            .borrow_mut()
            .push(format!("class:scroll {direction}"));
        Ok(false)
    }

    fn size_changed(&self, _icon: &StatusIcon, size: i32) -> Result<bool, StatusIconError> {
        self.0
            .borrow_mut()
            .push(format!("class:size-changed {size}"));
        Ok(false)
    }
}

fn handler_name(event: &StatusIconEvent) -> &'static str {
    match event {
        StatusIconEvent::Activate => "activate",
        StatusIconEvent::PopupMenu { .. } => "popup-menu",
        StatusIconEvent::ButtonPress(_) => "button-press",
        StatusIconEvent::ButtonRelease(_) => "button-release",
        StatusIconEvent::Scroll(_) | StatusIconEvent::HostScroll { .. } => "scroll",
        StatusIconEvent::QueryTooltip { .. } => "query-tooltip",
        StatusIconEvent::SizeChanged(_) => "size-changed",
    }
}

fn button(kind: GdkEventType, number: u32) -> GdkEvent {
    let mut event = GdkEvent::new(kind);
    event
        .set_payload(GdkEventPayload::Button {
            pointer: GdkPointerEvent::default(),
            button: number,
        })
        .unwrap();
    event
}

fn scroll(direction: GdkScrollDirection) -> GdkEvent {
    let mut event = GdkEvent::new(GdkEventType::Scroll);
    event
        .set_payload(GdkEventPayload::Scroll {
            pointer: GdkPointerEvent::default(),
            direction,
            delta: Default::default(),
            is_stop: false,
        })
        .unwrap();
    event
}

fn popup(button: u32, time: u32) -> StatusIconEvent {
    StatusIconEvent::PopupMenu {
        button: Some(button),
        timestamp: Some(time),
        x: 0,
        y: 0,
    }
}

fn tooltip_event(x: i32, y: i32, keyboard: bool) -> StatusIconEvent {
    StatusIconEvent::QueryTooltip {
        x,
        y,
        keyboard,
        tooltip: Tooltip::new(),
    }
}

/// (signal, case suffix, event, prints the return value)
fn emissions() -> Vec<(&'static str, &'static str, StatusIconEvent, bool)> {
    vec![
        ("activate", "", StatusIconEvent::Activate, false),
        ("popup-menu", "", popup(3, 1234), false),
        ("popup-menu", " button 0 time 0", popup(0, 0), false),
        (
            "button-press-event",
            "",
            StatusIconEvent::ButtonPress(button(GdkEventType::ButtonPress, 1)),
            true,
        ),
        (
            "button-press-event",
            " double",
            StatusIconEvent::ButtonPress(button(GdkEventType::DoubleButtonPress, 1)),
            true,
        ),
        (
            "button-release-event",
            "",
            StatusIconEvent::ButtonRelease(button(GdkEventType::ButtonRelease, 3)),
            true,
        ),
        (
            "scroll-event",
            "",
            StatusIconEvent::Scroll(scroll(GdkScrollDirection::Up)),
            true,
        ),
        (
            "scroll-event",
            " smooth",
            StatusIconEvent::Scroll(scroll(GdkScrollDirection::Smooth)),
            true,
        ),
        ("query-tooltip", "", tooltip_event(3, 4, false), true),
        (
            "query-tooltip",
            " keyboard",
            tooltip_event(-1, -1, true),
            true,
        ),
        ("size-changed", "", StatusIconEvent::SizeChanged(24), true),
        (
            "size-changed",
            " zero",
            StatusIconEvent::SizeChanged(0),
            true,
        ),
        (
            "size-changed",
            " negative",
            StatusIconEvent::SizeChanged(-5),
            true,
        ),
    ]
}

/// Emits the named signals' cases with false-, then true-returning handlers.
fn sweep_signals(title: &str, signals: &[&str]) {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new(title);
    for result in [false, true] {
        let log: Log = Rc::default();
        let icon = StatusIcon::with_class(ICON_ID, Rc::new(LogClass(log.clone()))).unwrap();
        let answer = Rc::new(Cell::new(result));
        let (sink, reply) = (log.clone(), answer.clone());
        icon.connect_event(move |event| {
            sink.borrow_mut()
                .push(format!("handler:{}", handler_name(event)));
            reply.get()
        });
        let label = if result {
            "handler true"
        } else {
            "handler false"
        };
        for (signal, suffix, event, prints) in emissions() {
            if !signals.contains(&signal) {
                continue;
            }
            let handled = icon.emit(event).unwrap_or(false);
            let entries = format!("[{}]", log.take().join(","));
            let got = if prints {
                format!("{entries} {}", i32::from(handled))
            } else {
                entries
            };
            let case = format!("{label}{suffix}");
            sweep.check(
                signal,
                &case,
                got.as_str(),
                table.want(&format!("{signal}|{case}")),
            );
        }
    }
    sweep.finish();
}

#[test]
fn status_icon_activate_and_popup_menu_run_the_class_first_and_ignore_handler_results_like_gtk() {
    sweep_signals(
        "status icon action class handlers",
        &["activate", "popup-menu"],
    );
}

#[test]
fn status_icon_button_and_scroll_class_handlers_follow_handlers_and_stop_on_true_like_gtk() {
    sweep_signals(
        "status icon pointer class handlers",
        &["button-press-event", "button-release-event", "scroll-event"],
    );
}

#[test]
fn status_icon_tooltip_and_size_class_handlers_follow_handlers_and_take_any_size_like_gtk() {
    sweep_signals(
        "status icon tooltip and size class handlers",
        &["query-tooltip", "size-changed"],
    );
}
