//! Module: hex_toolkit.tests.verify_gdk.g03.managed
//! Purpose: Prove gdk_drag_context_manage_dnd on a fake server: the refusals before the source is
//! bound to an event runtime, the core grab it takes, XTEST motion driving XDND to an aware
//! window of another client, and Escape cancelling the drag with the grab released.
//! Created: 2026-11-21
//! Architecture: A toplevel Window widget realizes on a FakeSession through a WindowEnvironment
//! whose native services are the session's manager and an EventRuntime on its context; its
//! GdkWindow is the drag source and IPC window, as GTK begins drags from its IPC window. Input
//! reaches the managed pump through the display's event source and the runtime's handler, as
//! gtk_init installs them, by iterating the session context; every wait is bounded.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::{PUMP_WAIT, SignalLog, shown_toplevel};
use crate::gdk_g03_support::next_raw;
use hex_toolkit::context::EventRuntime;
use hex_toolkit::gdk_drag::{
    GdkDragAction, GdkDragActions, GdkDragContext, GdkDragError, GdkDragPhase, GdkDragProtocol,
    drop_message_type,
};
use hex_toolkit::gdk_values::GdkAtomTable;
use hex_toolkit::{GdkWindow, Window, WindowEnvironment, WindowNativeServices};
use std::time::{Duration, Instant};

const SCENARIO_STACK_BYTES: usize = 64 * 1024 * 1024;
const STEP: Duration = Duration::from_millis(2);

fn on_big_stack(scenario: impl FnOnce() + Send + 'static) {
    let handle = std::thread::Builder::new()
        .stack_size(SCENARIO_STACK_BYTES)
        .spawn(scenario)
        .expect("scenario thread");
    if let Err(panic) = handle.join() {
        std::panic::resume_unwind(panic);
    }
}

/// Iterates the session context until the condition holds; false after PUMP_WAIT.
fn iterate_until(session: &FakeSession, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + PUMP_WAIT;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        let _ = session.context.iteration();
        std::thread::sleep(STEP);
    }
    condition()
}

/// A realized, mapped toplevel widget of the session and its native window.
fn toolkit_window(
    session: &FakeSession,
    runtime: &EventRuntime,
) -> (WindowEnvironment, Window, GdkWindow) {
    let environment = WindowEnvironment::new();
    environment.set_native_services(Some(WindowNativeServices {
        displays: session.manager.clone(),
        events: runtime.clone(),
    }));
    // gdk_event_handler_set(gtk_main_do_event) on the display's event source, as gtk_init does.
    assert!(session.manager.attach_event_context(&session.context));
    let events = runtime.downgrade();
    session
        .manager
        .event_queues()
        .handler_set(Some(std::rc::Rc::new(
            move |event: &hex_toolkit::gdk_event::GdkEvent| {
                if let Some(events) = events.upgrade() {
                    let _ = events.main_do_event(event);
                }
            },
        )));
    let window = Window::with_environment(&environment).expect("the window joins");
    let widget = window.widget();
    widget.show().unwrap();
    assert!(
        iterate_until(session, || widget.get_mapped()),
        "the toplevel maps"
    );
    let native = widget.get_window().expect("a native window");
    assert!(iterate_until(session, || native
        .is_logically_viewable()
        .unwrap_or(false)));
    (environment, window, native)
}

#[test]
fn manage_dnd_needs_a_bound_source_grabs_and_escape_cancels() {
    on_big_stack(|| {
        let fake = FakeX::plain();
        let session = FakeSession::open_core(&fake);
        let target = FakeSession::open(&fake);
        let dest = shown_toplevel(&target, 300, 50, 200, 200);
        target.run(dest.register_dnd()).unwrap();
        target.run(target.display.sync()).unwrap();
        let runtime = EventRuntime::new(session.context.clone());
        let (_environment, window, native) = toolkit_window(&session, &runtime);
        fake.tool_ok("xdotool", &["mousemove", "20", "20"]);
        let mut atoms = GdkAtomTable::new();
        let targets = vec![atoms.intern("text/plain", false).unwrap()];
        let context = session
            .run(GdkDragContext::begin_native(
                &native,
                &session.display,
                targets,
                None,
            ))
            .unwrap();
        let actions = GdkDragActions::new([GdkDragAction::Copy, GdkDragAction::Move]);
        // Not bound to a runtime yet, and only the source window can be the IPC window.
        assert!(matches!(
            session.run(context.manage_dnd(&native, actions)),
            Err(GdkDragError::EventQueueUnavailable)
        ));
        let other = session.toplevel(0, 0, 10, 10);
        assert!(matches!(
            session.run(context.manage_dnd(&other, actions)),
            Err(GdkDragError::DisplayMismatch)
        ));
        assert!(!session.manager.pointer_is_grabbed().unwrap());

        // GTK's IPC window gets motion through its seat grab's mask; HexTk's core motion
        // admission reads the window's own mask, so the source selects pointer motion here.
        let motion = hex_toolkit::gdk_event::GdkEventMask::POINTER_MOTION;
        session
            .run(native.set_events(native.get_events().union(motion)))
            .unwrap();
        session
            .run(context.bind_event_runtime(&session.display, &runtime))
            .unwrap();
        assert!(session.run(context.manage_dnd(&native, actions)).unwrap());
        assert!(
            session.manager.pointer_is_grabbed().unwrap(),
            "manage_dnd grabs the pointer"
        );
        assert_eq!(context.get_protocol(), GdkDragProtocol::Xdnd);
        assert_eq!(context.get_actions(), actions);
        assert!(
            !session.run(context.manage_dnd(&native, actions)).unwrap(),
            "a managed context is not managed twice"
        );
        let log = SignalLog::default();
        let sink = log.clone();
        context.connect_cancel(move |reason| sink.push(format!("cancel {reason:?}")));

        // Pointer motion over the aware window sends XdndEnter there.
        fake.tool_ok("xdotool", &["mousemove", "400", "150"]);
        let enter = target.atom("XdndEnter").id();
        let mut entered = false;
        let deadline = Instant::now() + PUMP_WAIT;
        while !entered && Instant::now() < deadline {
            let _ = session.context.iteration();
            entered = matches!(
                target.run(target.display.get_event()),
                Ok(Some(event)) if drop_message_type(&dest, &event) == Some(enter)
            );
            std::thread::sleep(STEP);
        }
        assert!(entered, "the managed motion enters the destination");
        assert_eq!(
            context.get_dest_window().map(|peer| peer.id()),
            Some(dest.native_window().id())
        );
        // Escape ends the drag with a user cancel and releases the grab.
        fake.tool_ok("xdotool", &["key", "Escape"]);
        assert!(iterate_until(&session, || log.len() == 1), "Escape cancels");
        assert_eq!(log.take(), ["cancel User"]);
        assert_eq!(context.phase(), GdkDragPhase::Cancelled);
        assert!(iterate_until(&session, || !session
            .manager
            .pointer_is_grabbed()
            .unwrap_or(true)));
        let leave = target.atom("XdndLeave").id();
        assert!(
            next_raw(&target, |event| drop_message_type(&dest, event)
                == Some(leave))
            .is_some(),
            "the destination is left"
        );
        assert!(session.run(context.manage_dnd(&native, actions)).is_err());
        assert!(!session.run(context.unmanage_native_core()));
        window.widget().destroy();
        session.display.close();
        assert!(session.run(context.manage_dnd(&native, actions)).is_err());
    });
}
