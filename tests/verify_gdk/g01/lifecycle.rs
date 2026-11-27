//! Module: hex_toolkit.tests.verify_gdk.g01.lifecycle
//! Purpose: Prove display lifecycles that need a server to change under the client: a server
//! that dies, input seats appearing and leaving, connections sharing one server, the default
//! group window, launch contexts, real server events and GDK program display arguments.
//! Created: 2026-11-21
//! Architecture: Tests drive xinput, window creation and server shutdown through the fake kit
//! and pump native events with bounded loops. Seat signal counts follow GTK 3.24.52 as probed
//! (V/probes/g01/seat_probe.c).

use crate::fakes::{FakeSession, FakeX, NATIVE_TIMEOUT};
use hex_toolkit::gdk_desktop::{
    GdkDefaultGroupFailure, GdkNativeDesktopError, GdkNativeDisplayManager,
    display_open_default_libgtk_only,
};
use hex_toolkit::gdk_program::{GdkInitialization, GdkProgram, GdkProgramError};
use hex_toolkit::x11::X11EventKind;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

const PUMP_WAIT: Duration = Duration::from_secs(3);
const PROGRAM: &str = "gdk-g01";

/// Translates native events through the manager until the condition holds or time runs out.
fn pump_until(session: &FakeSession, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + PUMP_WAIT;
    loop {
        if condition() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        let _ = session.run(session.manager.event_get());
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_dying_server_closes_the_display_with_an_error_and_clears_the_default() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.clone();
    let closed = Rc::new(RefCell::new(Vec::new()));
    let sink = closed.clone();
    display.connect_closed(move |error| sink.borrow_mut().push(*error));
    let defaults = Rc::new(RefCell::new(Vec::new()));
    let sink = defaults.clone();
    session
        .manager
        .connect_default_changed(move |display| sink.borrow_mut().push(display.is_some()));
    drop(fake);
    let deadline = Instant::now() + PUMP_WAIT;
    while !display.is_closed() && Instant::now() < deadline {
        let _ = session.run(display.has_pending());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        display.is_closed(),
        "the lost connection closes the display"
    );
    assert_eq!(*closed.borrow(), vec![true], "closed reports is_error once");
    assert_eq!(
        *defaults.borrow(),
        vec![false],
        "the default display goes away"
    );
    assert!(session.manager.list_displays().is_empty());
    assert!(session.run(display.flush()).is_err());
    display.close();
    assert_eq!(
        closed.borrow().len(),
        1,
        "closing a lost display emits nothing more"
    );
}

#[test]
fn xinput_master_devices_add_and_remove_seats() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.clone();
    assert_eq!(display.list_seats().len(), 1);
    let core = display.get_default_seat().unwrap();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (sink, probe) = (seen.clone(), display.clone());
    display.connect_seat_added(move |seat| {
        let listed = probe.list_seats().iter().any(|listed| listed == seat);
        sink.borrow_mut().push(format!(
            "added n={} listed={listed}",
            probe.list_seats().len()
        ));
    });
    let (sink, probe) = (seen.clone(), display.clone());
    display.connect_seat_removed(move |seat| {
        let listed = probe.list_seats().iter().any(|listed| listed == seat);
        sink.borrow_mut().push(format!(
            "removed n={} listed={listed}",
            probe.list_seats().len()
        ));
    });
    fake.tool_ok("xinput", &["create-master", "G01"]);
    assert!(
        pump_until(&session, || !seen.borrow().is_empty()),
        "the hierarchy change announces a seat"
    );
    assert_eq!(*seen.borrow(), vec!["added n=2 listed=true".to_owned()]);
    assert!(
        display.get_default_seat().is_some_and(|seat| seat == core),
        "the core seat stays default"
    );
    let added = display
        .list_seats()
        .into_iter()
        .find(|seat| *seat != core)
        .unwrap();
    assert!(added.get_pointer().is_some() && added.get_keyboard().is_some());

    fake.tool_ok("xinput", &["remove-master", "G01 pointer"]);
    assert!(pump_until(&session, || seen.borrow().len() == 2));
    assert_eq!(seen.borrow()[1], "removed n=1 listed=false");
    assert_eq!(display.list_seats().len(), 1);
    assert!(
        display.remove_seat(&added).is_ok_and(|removed| !removed),
        "a seat is removed once"
    );
}

#[test]
fn two_connections_to_one_server_are_independent_displays() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let second = session.open_more(&fake.name());
    assert!(second.identity() != session.display.identity());
    assert_eq!(second.get_name(), session.display.get_name());
    assert_eq!(session.manager.list_displays().len(), 2);
    assert_eq!(
        second.get_default_screen().get_root_window().id(),
        session.display.get_default_screen().get_root_window().id(),
        "both see the same root window"
    );
    session.display.close();
    session.run(second.flush()).unwrap();
    session.run(second.sync()).unwrap();
    assert!(
        session
            .manager
            .get_default_display()
            .is_some_and(|d| d.identity() == second.identity())
    );
}

#[test]
fn the_default_group_leader_is_created_once_per_display() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let first = session.run(session.display.get_default_group()).unwrap();
    let again = session.run(session.display.get_default_group()).unwrap();
    assert_eq!(first.native_window().id(), again.native_window().id());
    assert_eq!(first.get_display(), session.display.identity());
    let other = FakeSession::open(&fake);
    let theirs = other.run(other.display.get_default_group()).unwrap();
    assert!(theirs.native_window().id() != first.native_window().id());
    session.display.close();
    let refused = session
        .run(session.display.get_default_group())
        .err()
        .expect("a closed display has no group leader");
    assert!(matches!(refused.primary(), GdkDefaultGroupFailure::Closed));
}

#[test]
fn launch_contexts_belong_to_their_display_until_it_closes() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let context = session.display.get_app_launch_context().unwrap();
    let snapshot = context.snapshot();
    assert_eq!(snapshot.display, session.display.identity());
    assert_eq!((snapshot.desktop, snapshot.timestamp), (-1, 0));
    assert!(snapshot.screen.is_none() && snapshot.icon.is_none());
    assert!(
        context
            .native_display()
            .is_some_and(|d| d.identity() == session.display.identity())
    );
    assert_eq!(context.launch_display_name(), fake.name());
    let other = FakeSession::open(&fake);
    assert!(
        context
            .set_screen(Some(&other.display.get_default_screen().identity()))
            .is_err(),
        "a screen of another display is refused"
    );
    session.display.close();
    assert!(session.display.get_app_launch_context().is_err());
    assert_eq!(
        context.snapshot().display,
        session.display.identity(),
        "existing contexts stay"
    );
}

#[test]
fn mapping_a_window_queues_server_events_in_order() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let window = session.toplevel(10, 10, 40, 30);
    let id = window.native_window().id();
    session
        .run(window.set_events(hex_toolkit::gdk_event::GdkEventMask::STRUCTURE))
        .expect("event mask");
    session.run(window.show()).unwrap();
    session.run(display.sync()).unwrap();
    let deadline = Instant::now() + PUMP_WAIT;
    let mut mapped = false;
    while !mapped && Instant::now() < deadline {
        if !session.run(display.has_pending()).unwrap() {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        let peeked = session
            .run(display.peek_event())
            .unwrap()
            .expect("a pending event");
        let event = session
            .run(display.get_event())
            .unwrap()
            .expect("the same event");
        assert_eq!(peeked, event, "peek returns the event get then removes");
        mapped = matches!(event.kind, X11EventKind::Map { window, .. } if window == id);
    }
    assert!(mapped, "MapNotify for the shown window arrives");
}

#[test]
fn the_display_argument_selects_the_fake_server_for_gdk_initialization() {
    let fake = FakeX::plain();
    let program = GdkProgram::new(Some(PROGRAM)).unwrap();
    assert_eq!(program.get_display_arg_name(), None, "no --display yet");
    let manager = GdkNativeDisplayManager::with_program(program.clone());
    let context = hex_toolkit::MainContext::new();
    let early = context
        .wait_future(
            display_open_default_libgtk_only(&manager, None, NATIVE_TIMEOUT),
            NATIVE_TIMEOUT,
        )
        .unwrap();
    assert!(
        matches!(
            early,
            Err(GdkNativeDesktopError::Program(
                GdkProgramError::NotInitialized
            ))
        ),
        "the libgtk-only opener refuses before initialization"
    );
    let init = GdkInitialization::new(&manager);
    let mut arguments = vec![
        PROGRAM.to_owned(),
        format!("--display={}", fake.name()),
        "keep".to_owned(),
    ];
    let display = context
        .wait_future(
            init.init_check(&mut arguments, None, NATIVE_TIMEOUT),
            NATIVE_TIMEOUT,
        )
        .unwrap()
        .expect("the fake display opens");
    assert_eq!(
        arguments,
        vec![PROGRAM.to_owned(), "keep".to_owned()],
        "--display is consumed"
    );
    assert_eq!(program.get_display_arg_name(), Some(fake.name()));
    assert_eq!(display.get_name(), fake.name());
    let again = context
        .wait_future(
            display_open_default_libgtk_only(&manager, None, NATIVE_TIMEOUT),
            NATIVE_TIMEOUT,
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        again.identity(),
        display.identity(),
        "an open default display is reused"
    );

    display.close();
    let reopened = context
        .wait_future(
            display_open_default_libgtk_only(&manager, None, NATIVE_TIMEOUT),
            NATIVE_TIMEOUT,
        )
        .unwrap()
        .unwrap();
    assert!(
        reopened.identity() != display.identity(),
        "a closed default is replaced"
    );
    assert_eq!(
        reopened.get_name(),
        fake.name(),
        "the --display name is remembered"
    );
}

#[test]
fn display_argument_parsing_follows_goption_rules() {
    let program = GdkProgram::new(Some(PROGRAM)).unwrap();
    let mut arguments = vec![PROGRAM.to_owned(), "--display".to_owned(), ":7".to_owned()];
    program.parse_args(&mut arguments).unwrap();
    assert_eq!(program.get_display_arg_name().as_deref(), Some(":7"));
    assert_eq!(arguments, vec![PROGRAM.to_owned()]);

    let missing = GdkProgram::new(Some(PROGRAM)).unwrap();
    let mut arguments = vec![PROGRAM.to_owned(), "--display".to_owned()];
    assert_eq!(
        missing.parse_args(&mut arguments),
        Err(GdkProgramError::MissingOptionValue)
    );
    assert_eq!(
        missing.get_display_arg_name(),
        None,
        "a failed parse keeps no display"
    );

    let separated = GdkProgram::new(Some(PROGRAM)).unwrap();
    let mut arguments = vec![
        PROGRAM.to_owned(),
        "--".to_owned(),
        "--display=:9".to_owned(),
    ];
    separated.parse_args(&mut arguments).unwrap();
    assert_eq!(
        separated.get_display_arg_name(),
        None,
        "arguments after -- are not options"
    );
}

#[test]
fn reentrant_display_opened_handlers_see_the_registered_display() {
    let first = FakeX::plain();
    let manager = GdkNativeDisplayManager::new();
    let context = hex_toolkit::MainContext::new();
    let calls = Rc::new(Cell::new(0));
    let (counter, observed) = (calls.clone(), manager.clone());
    manager.connect_display_opened(move |display| {
        counter.set(counter.get() + 1);
        assert!(
            observed
                .list_displays()
                .iter()
                .any(|d| d.identity() == display.identity())
        );
        // Changing the default from the handler is allowed and sticks.
        observed.set_default_display(None).unwrap();
        observed.set_default_display(Some(display)).unwrap();
    });
    let display = context
        .wait_future(
            manager.open_display(&first.name(), None, NATIVE_TIMEOUT),
            NATIVE_TIMEOUT,
        )
        .unwrap()
        .unwrap();
    assert_eq!(calls.get(), 1);
    assert!(
        manager
            .get_default_display()
            .is_some_and(|d| d.identity() == display.identity())
    );
}
