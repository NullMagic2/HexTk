//! Module: hex_toolkit.tests.verify_hex.clip.cycle
//! Purpose: Prove a clipboard task left queued on a main context frees the context, the
//! clipboard, its X11 backend and the selection worker's connection once outside handles drop.
//! Created: 2026-12-01
//! Architecture: Nothing iterates the context after the last outside handle drops. Weak handles
//! show what is freed; a raw Xvfb peer watching the worker's selection window sees its
//! DestroyNotify, which the server sends only when the worker's connection closes.

use crate::hex_h03b_support::{NATIVE_WAIT, POLL_STEP, atom, connect, next_event};
use crate::hex_h05_support::{bind_text_services, on_scenario_stack};
use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::clipboard::ClipboardRuntime;
use hex_toolkit::entry::Entry;
use hex_toolkit::selection_data::SelectionTarget;
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::x11::{X11Connection, X11EventKind, X11EventMask, X11PeerWindow};
use hex_toolkit::{GdkNativeDisplayManager, MainContext, Window};
use std::rc::Rc;
use std::time::Instant;

const SELECTION: &str = "HEX_CLIP_CYCLE_SELECTION";
const PRIMARY: &str = "PRIMARY";
const PROGRAM_NAME: &str = "verify_hex_clip_cycle";

/// The window owning the selection now, as the server reports it.
fn owner(peer: &mut X11Connection, selection: &str) -> Option<X11PeerWindow> {
    let selection = atom(peer, selection);
    peer.get_selection_owner(selection).unwrap().window
}

/// Asks for the owner window's DestroyNotify; the reply orders the request before later drops.
fn watch_destroy(peer: &mut X11Connection, window: X11PeerWindow) {
    peer.set_peer_event_mask(window, X11EventMask::STRUCTURE)
        .unwrap();
    peer.synchronize().unwrap();
}

/// True once the server destroyed the window, which it does when its connection closes.
fn destroyed(peer: &mut X11Connection, window: X11PeerWindow) -> bool {
    let mut errors = Vec::new();
    next_event(peer, &mut errors, |event| {
        matches!(event.kind, X11EventKind::Destroy { window: gone, .. } if gone == window.id())
    })
    .is_some()
}

#[test]
fn a_queued_clipboard_task_frees_its_context_clipboard_and_selection_connection() {
    let mut peer = connect();
    let context = MainContext::new();
    let manager = GdkNativeDisplayManager::new();
    let name = std::env::var("DISPLAY").expect("xvfb-run provides DISPLAY");
    let cookie = hex_toolkit::toolkit_init::xauthority_cookie(&name);
    let display = context
        .wait_future(
            manager.open_display(&name, cookie, NATIVE_WAIT),
            NATIVE_WAIT,
        )
        .expect("display opening finishes")
        .expect("Xvfb display opens");
    let runtime = ClipboardRuntime::native(
        context.clone(),
        Rc::new(|| hex_toolkit::gdk_desktop::GDK_CURRENT_TIME),
    );
    let selection = SelectionTarget::new(SELECTION).unwrap();
    let clipboard = runtime.get(&display.identity(), selection).unwrap();
    assert!(
        clipboard.wait(clipboard.set_text("cycle")).unwrap(),
        "the backend's worker claims the selection"
    );
    let worker_window = owner(&mut peer, SELECTION).expect("the worker window owns it");
    watch_destroy(&mut peer, worker_window);

    // Queued like an Entry's PRIMARY task: the future holds the clipboard; nothing runs it.
    let request = clipboard.request_owner();
    context.spawn_local(async move {
        let _ = request.await;
    });
    clipboard.set_can_store(None).unwrap();
    assert!(
        context.pending_tasks() >= 1,
        "the clipboard tasks stay queued"
    );
    let weak_context = context.downgrade();
    let weak_clipboard = clipboard.downgrade();
    drop((clipboard, runtime, context));

    assert!(
        weak_context.upgrade().is_none(),
        "no queued task keeps its own main context"
    );
    assert!(
        weak_clipboard.upgrade().is_none(),
        "the queued tasks retired with the context"
    );
    assert!(
        destroyed(&mut peer, worker_window),
        "the selection worker's connection closed"
    );
    assert_eq!(
        owner(&mut peer, SELECTION),
        None,
        "the selection died with it"
    );
    drop((display, manager));
}

/// Display round trips, each followed by the tasks it readied, until the pending count repeats
/// and PRIMARY is owned: the toplevel's map work (which holds it while running) has finished.
fn settle_native(
    context: &MainContext,
    window: &Window,
    peer: &mut X11Connection,
) -> Option<X11PeerWindow> {
    let widget = window.widget();
    let native = widget.get_window().expect("native window");
    let pointer = widget
        .get_display()
        .unwrap()
        .native_display()
        .expect("native display")
        .get_default_seat()
        .expect("default seat")
        .get_pointer()
        .expect("master pointer");
    let start = Instant::now();
    let mut previous = None;
    while start.elapsed() < NATIVE_WAIT {
        context
            .wait_future(pointer.query_state(&native), NATIVE_WAIT)
            .expect("pointer query finishes")
            .expect("pointer query succeeds");
        while context.has_ready_tasks() && start.elapsed() < NATIVE_WAIT {
            let _ = context.iteration();
        }
        let pending = Some(context.pending_tasks());
        let owned = owner(peer, PRIMARY);
        if pending == previous && owned.is_some() {
            return owned;
        }
        previous = pending;
    }
    None
}

#[test]
fn a_realized_entry_left_with_a_queued_primary_claim_frees_its_selection_connection() {
    on_scenario_stack(|| {
        let mut peer = connect();
        let runtime = ApplicationRuntime::default();
        let init = GtkInitialization::new(&runtime);
        let mut arguments = vec![PROGRAM_NAME.to_owned()];
        let context = runtime.context();
        assert!(
            context
                .wait_future(init.init_check(&mut arguments), NATIVE_WAIT)
                .expect("gtk_init_check finishes"),
            "Xvfb display must open"
        );
        let entry = Entry::new("primary cycle").unwrap();
        let window = Window::with_environment(&runtime.window_environment()).unwrap();
        bind_text_services(&window.widget());
        window
            .set_child(Some(&OwnedWidget::new(entry.clone())))
            .unwrap();
        window.widget().show_all().unwrap();
        let start = Instant::now();
        while start.elapsed() < NATIVE_WAIT && !window.widget().get_mapped() {
            let _ = context.iteration();
            std::thread::sleep(POLL_STEP);
        }
        assert!(entry.widget().get_realized(), "the entry realizes");
        entry.editable().select_region(0, Some(7));
        let worker_window = settle_native(&context, &window, &mut peer)
            .expect("the entry's clipboard claims PRIMARY");
        watch_destroy(&mut peer, worker_window);
        let primary = SelectionTarget::new(PRIMARY).unwrap();
        let weak_clipboard = entry.widget().get_clipboard(primary).unwrap().downgrade();

        // A new selection queues another claim; nothing runs it.
        let pending = context.pending_tasks();
        entry.editable().select_region(2, Some(9));
        assert!(
            context.pending_tasks() > pending,
            "a PRIMARY claim is queued"
        );
        window.widget().destroy();
        let weak_context = context.downgrade();
        drop((entry, window, context, init, runtime));

        assert!(
            weak_context.upgrade().is_none(),
            "the queued claim keeps no main context"
        );
        assert!(
            weak_clipboard.upgrade().is_none(),
            "the queued claim released its clipboard"
        );
        assert!(
            destroyed(&mut peer, worker_window),
            "the PRIMARY worker's connection closed"
        );
        assert_eq!(owner(&mut peer, PRIMARY), None, "PRIMARY died with it");
    });
}
